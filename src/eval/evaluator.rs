//! Top-level score evaluator: statement execution, pattern commitment,
//! command preparation, signal/slot resolution, and bus validation.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use crate::builtin;
use crate::error::{Error, Result};
use crate::eval::command::{
    CommandMeta, CommandRecipe, Pattern, PreparedCommand, Voice, FILL_REL_EPS,
};
use crate::eval::compile::BlockCompiler;
use crate::eval::program::{quiet_window_samples, BlockTemplate};
use crate::eval::render::{render_patterns, render_with_buses, uses_score_buses};
use crate::eval::scope::{parse_scalar, LocalFrame, ScopeEnv};
use crate::eval::signal::{
    build_post_bus_tracks, parse_env, parse_lfo, parse_ramp, parse_slide, ResolvedSignal,
    SignalParam,
};
use crate::eval::{reject_sentinels, RenderOutcome};
use crate::expr::Expr;
use crate::params::{self, SeqKind, SlotSeq};
use crate::progress::{RenderProgress, Shutdown};
use crate::score::{
    Block, BusBlock, Command, CommandTarget, Item, PatternBlock, PatternCall, PatternStep,
    Statement,
};
use crate::signal::SlideRecipe;
use crate::signal_expr::{self, RawSignalExpr};
use crate::util::is_identifier;

/// A signal declaration: unevaluated constructor text and its source line.
#[derive(Debug, Clone)]
struct SignalDecl {
    value: String,
    line: usize,
}

pub(crate) struct Evaluator {
    slots: HashMap<String, String>,
    signals: HashMap<String, SignalDecl>,
    pub(crate) blocks: HashMap<String, Block>,
    /// Score-level `@NAME:` bus definitions, in source order.
    buses: Vec<BusBlock>,
    /// Global variable bindings and scope-aware text expansion.
    pub(crate) env: ScopeEnv,
    /// Reusable `%name:` pattern block definitions.
    pattern_blocks: HashMap<String, PatternBlock>,
    /// A pending `repeat N` count for the open pattern.
    pending_repeat: Option<usize>,
    /// Active pattern-block call names, for cycle detection.
    pattern_call_stack: Vec<String>,
    seen_music: bool,
    declared_sample_rate: bool,
    declared_channels: bool,
    declared_bits: bool,
    /// The open pattern's prepared commands, rendered from the pattern's time
    /// zero.
    pending: Vec<PreparedCommand>,
    /// The open pattern's logical duration in seconds (the maximum command
    /// duration), which is independent of the rendered buffer length.
    pending_duration: f64,
    /// True once at least one command has joined the open pattern.
    pattern_open: bool,
    /// Selected patterns, in source order. A later `/` clears this to move the
    /// selection goalpost while leaving the mutable score state intact.
    patterns: Vec<Pattern>,
    /// Every bus ever sent to by any prepared command or `@bus:` block,
    /// accumulated across selection markers for typo protection.
    ever_sent_buses: HashSet<String>,
    /// Every bus ever read by any prepared command or `@bus:` block.
    ever_read_buses: HashSet<String>,
}

impl Evaluator {
    pub(crate) fn new() -> Self {
        Evaluator {
            slots: HashMap::new(),
            signals: HashMap::new(),
            blocks: HashMap::new(),
            buses: Vec::new(),
            env: ScopeEnv::default(),
            pattern_blocks: HashMap::new(),
            pending_repeat: None,
            pattern_call_stack: Vec::new(),
            seen_music: false,
            declared_sample_rate: false,
            declared_channels: false,
            declared_bits: false,
            pending: Vec::new(),
            pending_duration: 0.0,
            pattern_open: false,
            patterns: Vec::new(),
            ever_sent_buses: HashSet::new(),
            ever_read_buses: HashSet::new(),
        }
    }

    fn record_command_buses(&mut self, recipe: &CommandRecipe) {
        if let Some(route) = &recipe.route {
            self.ever_sent_buses.insert(route.clone());
        }
        for (target, _) in &recipe.sends {
            self.ever_sent_buses.insert(target.clone());
        }
        let template = &recipe.dsp;
        for target in &template.post_bus.send_targets {
            self.ever_sent_buses.insert(target.clone());
        }
        for name in template
            .pre_bus
            .bus_reads
            .iter()
            .chain(template.post_bus.bus_reads.iter())
        {
            self.ever_read_buses.insert(name.clone());
        }
    }

    pub(crate) fn exec_item(&mut self, item: &Item) -> Result<()> {
        match item {
            Item::Separator => self.commit_pattern(),
            Item::SelectionStart => {
                self.commit_pattern()?;
                self.patterns.clear();
                Ok(())
            }
            Item::SelectionEnd => self.commit_pattern(),
            Item::Statement(statement) => self.exec(statement),
        }
    }

    fn exec(&mut self, statement: &Statement) -> Result<()> {
        match statement {
            Statement::Settings { line, assignments } => {
                if self.pattern_open {
                    return Err(Error::at(
                        *line,
                        "settings must appear before a pattern or after a blank line",
                    ));
                }
                for (name, value) in assignments {
                    self.define_global(name, value, *line)?;
                }
                Ok(())
            }
            Statement::Slot { line, name, value } => {
                if self.pattern_open {
                    return Err(Error::at(
                        *line,
                        "slot definitions must appear before a pattern or after a blank line",
                    ));
                }
                self.seen_music = true;
                self.slots.insert(name.clone(), value.clone());
                Ok(())
            }
            Statement::Signal { line, name, value } => {
                if self.pattern_open {
                    return Err(Error::at(
                        *line,
                        "signal definitions must appear before a pattern or after a blank line",
                    ));
                }
                self.seen_music = true;
                self.signals.insert(
                    name.clone(),
                    SignalDecl {
                        value: value.clone(),
                        line: *line,
                    },
                );
                Ok(())
            }
            Statement::Block(block) => {
                if self.pattern_open {
                    return Err(Error::at(
                        block.line,
                        "block definitions must appear before a pattern or after a blank line",
                    ));
                }
                self.seen_music = true;
                self.blocks.insert(block.name.clone(), block.clone());
                Ok(())
            }
            Statement::Bus(bus) => {
                if self.pattern_open {
                    return Err(Error::at(
                        bus.line,
                        "bus definitions must appear before a pattern or after a blank line",
                    ));
                }
                self.seen_music = true;
                if self.buses.iter().any(|defined| defined.name == bus.name) {
                    return Err(Error::at(
                        bus.line,
                        format!("bus '@{}' is already defined", bus.name),
                    ));
                }
                self.buses.push(bus.clone());
                Ok(())
            }
            Statement::Command(command) => {
                self.reject_statement_after_repeat(command.line)?;
                self.push_command(command, None)
            }
            Statement::PatternBlock(block) => {
                if self.pattern_open {
                    return Err(Error::at(
                        block.line,
                        "pattern block definitions must appear before a pattern or after a blank line",
                    ));
                }
                self.seen_music = true;
                self.pattern_blocks
                    .insert(block.name.clone(), block.clone());
                Ok(())
            }
            Statement::PatternCall(call) => {
                self.reject_statement_after_repeat(call.line)?;
                self.seen_music = true;
                self.pattern_open = true;
                let mut stack = std::mem::take(&mut self.pattern_call_stack);
                let result = self.expand_pattern_call(call, None, &mut stack);
                self.pattern_call_stack = stack;
                result
            }
            Statement::Repeat { line, count } => {
                if !self.pattern_open {
                    return Err(Error::at(*line, "repeat must follow a pattern"));
                }
                if self.pending_repeat.is_some() {
                    return Err(Error::at(
                        *line,
                        "repeat must be the last line of a pattern",
                    ));
                }
                self.pending_repeat = Some(self.eval_repeat_count(count, *line)?);
                Ok(())
            }
        }
    }

    /// Reject a command or pattern call placed after a `repeat`.
    fn reject_statement_after_repeat(&self, line: usize) -> Result<()> {
        if self.pending_repeat.is_some() {
            return Err(Error::at(line, "repeat must be the last line of a pattern"));
        }
        Ok(())
    }

    /// Evaluate a `repeat N` count: an exact integer in `1..=10_000`.
    fn eval_repeat_count(&self, count: &str, line: usize) -> Result<usize> {
        let mut stack = Vec::new();
        let expanded = self.env.expand(count, line, None, &mut stack)?;
        let value = parse_scalar(&expanded, line)?;
        if !(value.is_finite() && value.fract() == 0.0) {
            return Err(Error::at(line, "repeat count must be an exact integer"));
        }
        if !(1.0..=10_000.0).contains(&value) {
            return Err(Error::at(line, "repeat count must be between 1 and 10000"));
        }
        Ok(value as usize)
    }

    /// Prepare and enqueue one command, optionally under an inherited scope.
    fn push_command(
        &mut self,
        command: &Command,
        base_scope: Option<Rc<LocalFrame>>,
    ) -> Result<()> {
        self.seen_music = true;
        self.pattern_open = true;
        let prepared = self.prepare_command(command, base_scope)?;
        self.record_command_buses(&prepared.recipe);
        self.pending_duration = self.pending_duration.max(prepared.values.logical_duration);
        self.pending.push(prepared);
        Ok(())
    }

    /// Expand a `: %name k=v ...` call into the open pattern.
    ///
    /// Override bindings form a [`LocalFrame`] chained onto `base`, so nested
    /// calls inherit the caller's overrides unless they shadow them.
    fn expand_pattern_call(
        &mut self,
        call: &PatternCall,
        base: Option<Rc<LocalFrame>>,
        stack: &mut Vec<String>,
    ) -> Result<()> {
        let Some(block) = self.pattern_blocks.get(&call.name).cloned() else {
            return Err(Error::at(
                call.line,
                format!("undefined pattern block '%{}'", call.name),
            ));
        };
        if stack.contains(&call.name) {
            return Err(Error::at(
                call.line,
                format!("cyclic pattern block reference '%{}'", call.name),
            ));
        }
        let mut scope = base;
        let mut seen: Vec<&str> = Vec::new();
        for (name, value) in &call.params {
            if seen.contains(&name.as_str()) {
                return Err(Error::at(
                    call.line,
                    format!("duplicate parameter '{}'", name),
                ));
            }
            seen.push(name);
            builtin::check_local_binding(name, call.line)?;
            if matches!(name.as_str(), "pitch" | "degree" | "tie") {
                return Err(Error::at(
                    call.line,
                    format!("'{}' cannot be overridden on a pattern call", name),
                ));
            }
            scope = Some(Rc::new(LocalFrame {
                name: name.clone(),
                source: value.clone(),
                line: call.line,
                parent: scope,
            }));
        }
        stack.push(call.name.clone());
        let result = (|| {
            for step in &block.body {
                match step {
                    PatternStep::Command(command) => {
                        self.push_command(command, scope.clone())?;
                    }
                    PatternStep::Call(inner) => {
                        self.expand_pattern_call(inner, scope.clone(), stack)?;
                    }
                }
            }
            Ok(())
        })();
        stack.pop();
        result
    }

    /// Commit the open pattern into the selected-pattern list and clear it.
    fn commit_pattern(&mut self) -> Result<()> {
        if !self.pattern_open {
            return Ok(());
        }
        let mut commands = std::mem::take(&mut self.pending);
        let pattern_logical = self.pending_duration;
        let repeat = self.pending_repeat.take().unwrap_or(1);
        // Fill the commands once against the logical length; each repetition
        // then rebuilds independent voices whose `score_start` advances by
        // `pattern_logical`, so `sync=free` signals run continuously.
        for command in &mut commands {
            if command.values.logical_duration < pattern_logical * (1.0 - FILL_REL_EPS) {
                command.values = command.recipe.fill(pattern_logical)?;
            }
        }
        for _ in 0..repeat {
            let mut voices: Vec<Voice> = Vec::new();
            let mut metas: Vec<CommandMeta> = Vec::new();
            let mut rendered_len = 0usize;
            for command in &commands {
                let command_index = metas.len();
                let template = &command.recipe.dsp;
                let bus = template.has_bus;
                let post_mods = if bus {
                    build_post_bus_tracks(&template.post_bus.mods)
                } else {
                    Vec::new()
                };
                let built = command
                    .recipe
                    .build_voices(&command.values.notes, command_index)?;
                let mut active_end = command.values.logical_end_sample;
                for voice in &built {
                    active_end = active_end.max(voice.end);
                }
                let sr = command.recipe.sample_rate;
                let (quiet_samples, max_end) = if bus {
                    let quiet = quiet_window_samples(&template.post_bus.nodes, sr);
                    let tail_samples = (template.tail * sr).round() as usize;
                    (quiet, active_end + tail_samples)
                } else {
                    (0, active_end)
                };
                metas.push(CommandMeta {
                    line: command.recipe.line,
                    bus,
                    template: template.clone(),
                    post_mods,
                    route: command
                        .recipe
                        .route
                        .clone()
                        .unwrap_or_else(|| "master".to_string()),
                    sends: command.recipe.sends.clone(),
                    active_end,
                    quiet_samples,
                    max_end,
                });
                rendered_len = rendered_len.max(max_end);
                voices.extend(built);
            }
            self.patterns.push(Pattern {
                voices,
                commands: metas,
                logical_duration: pattern_logical,
                rendered_len,
            });
        }
        self.pending_duration = 0.0;
        self.pattern_open = false;
        Ok(())
    }

    fn define_global(&mut self, name: &str, value: &str, line: usize) -> Result<()> {
        builtin::check_global_binding(name, line)?;
        match name {
            "sr" => {
                self.check_top_level(name, line)?;
                if self.declared_sample_rate {
                    return Err(Error::at(line, "sr may only be declared once"));
                }
                self.declared_sample_rate = true;
            }
            "ch" => {
                self.check_top_level(name, line)?;
                if self.declared_channels {
                    return Err(Error::at(line, "ch may only be declared once"));
                }
                self.declared_channels = true;
            }
            "bits" => {
                self.check_top_level(name, line)?;
                if self.declared_bits {
                    return Err(Error::at(line, "bits may only be declared once"));
                }
                self.declared_bits = true;
            }
            _ => {}
        }
        self.env
            .insert_global(name.to_string(), value.to_string(), line);
        Ok(())
    }

    fn check_top_level(&self, name: &str, line: usize) -> Result<()> {
        if self.seen_music {
            return Err(Error::at(
                line,
                format!(
                    "'{}' must be declared before the first slot definition or command",
                    name
                ),
            ));
        }
        Ok(())
    }

    /// Reject bus references that are neither defined nor paired with a
    /// complementary send/read anywhere in the score.
    fn validate_buses(&self, bus_templates: &[BlockTemplate]) -> Result<()> {
        let defined: HashSet<&str> = self.buses.iter().map(|bus| bus.name.as_str()).collect();
        let mut sent: HashMap<String, usize> = HashMap::new();
        let mut read: HashMap<String, usize> = HashMap::new();
        for pattern in &self.patterns {
            for meta in &pattern.commands {
                if meta.route != "master" {
                    sent.entry(meta.route.clone()).or_insert(meta.line);
                }
                for (target, _) in &meta.sends {
                    sent.entry(target.clone()).or_insert(meta.line);
                }
                let t = &meta.template;
                for target in &t.post_bus.send_targets {
                    sent.entry(target.clone()).or_insert(meta.line);
                }
                for name in t
                    .pre_bus
                    .bus_reads
                    .iter()
                    .chain(t.post_bus.bus_reads.iter())
                {
                    read.entry(name.clone()).or_insert(meta.line);
                }
            }
        }
        for (index, bus) in self.buses.iter().enumerate() {
            if bus.name != "master" {
                sent.entry(bus.route.clone().unwrap_or_else(|| "master".to_string()))
                    .or_insert(bus.line);
            }
            let template = &bus_templates[index];
            for target in &template.post_bus.send_targets {
                sent.entry(target.clone()).or_insert(bus.line);
            }
            for name in &template.post_bus.bus_reads {
                read.entry(name.clone()).or_insert(bus.line);
            }
        }
        for (name, line) in &sent {
            if name != "master"
                && !defined.contains(name.as_str())
                && !self.ever_read_buses.contains(name)
            {
                return Err(Error::at(*line, format!("undefined bus '@{}'", name)));
            }
        }
        for (name, line) in &read {
            if name != "master"
                && !defined.contains(name.as_str())
                && !self.ever_sent_buses.contains(name)
            {
                return Err(Error::at(*line, format!("undefined bus '@{}'", name)));
            }
        }
        Ok(())
    }

    fn command_scope(
        &self,
        command: &Command,
        base_scope: Option<Rc<LocalFrame>>,
    ) -> Result<Option<Rc<LocalFrame>>> {
        let mut locals: Option<Rc<LocalFrame>> = base_scope;
        let mut seen: Vec<&str> = Vec::new();
        for (name, value) in &command.params {
            if seen.contains(&name.as_str()) {
                return Err(Error::at(
                    command.line,
                    format!("duplicate parameter '{}'", name),
                ));
            }
            seen.push(name);
            builtin::check_local_binding(name, command.line)?;
            locals = Some(Rc::new(LocalFrame {
                name: name.clone(),
                source: value.clone(),
                line: command.line,
                parent: locals,
            }));
        }
        Ok(locals)
    }

    fn prepare_command(
        &self,
        command: &Command,
        base_scope: Option<Rc<LocalFrame>>,
    ) -> Result<PreparedCommand> {
        let line = command.line;
        let locals = self.command_scope(command, base_scope)?;
        let scope = locals.as_ref();

        let (sample_rate, _channels, _bits) = self.env.output_settings(line)?;

        let mut sends: Vec<(String, f64)> = Vec::new();
        for (target, gain) in &command.sends {
            if sends.iter().any(|(name, _)| name == target) {
                return Err(Error::at(line, format!("duplicate send to '@{}'", target)));
            }
            let gain = match gain {
                Some(expr) => {
                    let mut stack = Vec::new();
                    let expanded = self.env.expand(expr, line, scope, &mut stack)?;
                    let value = parse_scalar(&expanded, line)?;
                    if !value.is_finite() {
                        return Err(Error::at(line, "send gain must be finite"));
                    }
                    value
                }
                None => 1.0,
            };
            sends.push((target.clone(), gain));
        }

        let (bpm, bpm_line) = self.env.eval_number("bpm", scope, line)?;
        if !(bpm.is_finite() && bpm > 0.0) {
            return Err(Error::at(bpm_line, "bpm must be a finite positive number"));
        }
        let scale = self.env.eval_scale("scale", scope, line)?;
        let root = self.env.eval_root("root", scope, line)?;
        let (mode, _mode_line) = self.env.eval_integer("mode", scope, line)?;

        let (step_source, step_line) = self.env.source_or_default("step", scope, line)?;
        let step = params::parse_timed_expr(&step_source, step_line)?;

        let (duration_source, duration_line) = match self.env.binding_source("dur", scope)? {
            Some(found) => found,
            None => (step_source.clone(), step_line),
        };
        let duration = params::parse_timed_expr(&duration_source, duration_line)?;

        let pitch_source = self.env.binding_source("pitch", scope)?;
        let degree_source = self.env.binding_source("degree", scope)?;
        if pitch_source.is_some() && degree_source.is_some() {
            return Err(Error::at(
                line,
                "'pitch' and 'degree' are mutually exclusive",
            ));
        }
        let pitch = match pitch_source {
            Some((source, source_line)) => {
                self.parse_signal_param(&source, source_line, scope, bpm, "pitch")?
            }
            None => SignalParam::Expr(ResolvedSignal::Num(69.0)),
        };
        let degree = match degree_source {
            Some((source, source_line)) => {
                Some(self.parse_signal_param(&source, source_line, scope, bpm, "degree")?)
            }
            None => None,
        };

        let (transpose_source, transpose_line) =
            self.env.source_or_default("transpose", scope, line)?;
        let transpose =
            self.parse_signal_param(&transpose_source, transpose_line, scope, bpm, "transpose")?;

        let (amp_source, amp_line) = self.env.source_or_default("amp", scope, line)?;
        let amp = self.parse_signal_param(&amp_source, amp_line, scope, bpm, "amp")?;

        let tie = match self.env.binding_source("tie", scope)? {
            Some((source, source_line)) => params::parse_tie_expr(&source, source_line)?,
            None => Expr::Num(0.0),
        };

        let pitch_map =
            self.resolve_slots(&command.prefix, &pitch.slots(), SeqKind::Pitch, line)?;
        let degree_refs = degree.as_ref().map(SignalParam::slots).unwrap_or_default();
        let degree_map =
            self.resolve_slots(&command.prefix, &degree_refs, SeqKind::Degree, line)?;
        let transpose_map = self.resolve_slots(
            &command.prefix,
            &transpose.slots(),
            SeqKind::Transpose,
            line,
        )?;
        let amp_map = self.resolve_slots(&command.prefix, &amp.slots(), SeqKind::Amp, line)?;
        let step_map =
            self.resolve_slots(&command.prefix, &step.slots(), SeqKind::Duration, line)?;
        let duration_map =
            self.resolve_slots(&command.prefix, &duration.slots(), SeqKind::Duration, line)?;
        // `tie=` is boolean data: numeric array/compact slots, rejecting
        // duration tokens like `[1/2b]`.
        let tie_map = self.resolve_slots(&command.prefix, &tie.slots(), SeqKind::Numeric, line)?;

        // A named block and an inline `: line` compile through the identical
        // block pipeline; only the `Block` value differs.
        let owned_block;
        let block: &Block = match &command.target {
            CommandTarget::Named(name) => self
                .blocks
                .get(name)
                .ok_or_else(|| Error::at(command.line, format!("unknown command '{}'", name)))?,
            CommandTarget::Inline(body) => {
                owned_block = Block {
                    line,
                    name: "<inline>".to_string(),
                    body: body.clone(),
                };
                &owned_block
            }
        };
        let mut compiler = BlockCompiler::new(self, block, locals.clone(), bpm, sample_rate as f64);
        compiler.compile(block)?;
        let template = compiler.finish()?;

        // `&slot` references resolve per sequence kind: `SeqKind::Amp` for
        // `osc amp=` / `gain level=`, `SeqKind::Numeric` otherwise.
        let mut numeric: Vec<String> = Vec::new();
        let mut amps: Vec<String> = Vec::new();
        let mut durations: Vec<String> = Vec::new();
        for (signal, kind) in template
            .pre_bus
            .mods
            .iter()
            .zip(template.pre_bus.mod_kinds.iter())
            .chain(
                template
                    .post_bus
                    .mods
                    .iter()
                    .zip(template.post_bus.mod_kinds.iter()),
            )
        {
            let refs = match kind {
                SeqKind::Amp => &mut amps,
                SeqKind::Duration => &mut durations,
                SeqKind::Numeric => &mut numeric,
                // Pitch/Degree/Transpose slots never back a DSP mod.
                _ => &mut numeric,
            };
            for name in signal.slots() {
                if !refs.contains(&name) {
                    refs.push(name);
                }
            }
        }
        let dsp_slots = self.resolve_slots(&command.prefix, &numeric, SeqKind::Numeric, line)?;
        let dsp_amp_slots = self.resolve_slots(&command.prefix, &amps, SeqKind::Amp, line)?;
        // Duration mods read seconds: pre-convert typed beat/ms steps here so
        // the scalar track evaluator can consume them directly.
        let dsp_duration_slots = self
            .resolve_slots(&command.prefix, &durations, SeqKind::Duration, line)?
            .into_iter()
            .map(|(name, seq)| (name, seq.durations_to_seconds(bpm)))
            .collect();

        let recipe = CommandRecipe {
            line,
            pitch,
            degree,
            transpose,
            amp,
            step,
            duration,
            tie,
            pitch_map,
            degree_map,
            transpose_map,
            amp_map,
            step_map,
            duration_map,
            tie_map,
            root,
            scale_offsets: Arc::from(scale.mode_offsets(mode)),
            bpm,
            sample_rate: sample_rate as f64,
            dsp: Arc::new(template),
            dsp_slots,
            dsp_amp_slots,
            dsp_duration_slots,
            route: command.route.clone(),
            sends,
        };
        let values = recipe.materialize(recipe.note_count())?;
        Ok(PreparedCommand { recipe, values })
    }

    fn parse_signal_param(
        &self,
        source: &str,
        source_line: usize,
        scope: Option<&Rc<LocalFrame>>,
        bpm: f64,
        name: &str,
    ) -> Result<SignalParam> {
        if source == "." {
            if name == "amp" {
                return Err(Error::at(source_line, "'.' is not a valid amp value"));
            }
            return Ok(SignalParam::Rest);
        }
        // Command-level `pitch=`/`degree=` accept chord atoms; every other
        // parameter (and all monophonic DSP contexts) rejects them.
        let raw = if name == "pitch" || name == "degree" {
            signal_expr::parse_chord_signal_expr(source, name == "pitch", source_line)?
        } else {
            signal_expr::parse_signal_expr(source, false, source_line)?
        };
        Ok(SignalParam::Expr(self.resolve_signal(
            &raw,
            scope,
            source_line,
            bpm,
        )?))
    }

    /// Resolve the `~` references in a raw signal expression in the current scope.
    pub(crate) fn resolve_signal(
        &self,
        raw: &RawSignalExpr,
        scope: Option<&Rc<LocalFrame>>,
        line: usize,
        bpm: f64,
    ) -> Result<ResolvedSignal> {
        Ok(match raw {
            RawSignalExpr::Num(value) => ResolvedSignal::Num(*value),
            RawSignalExpr::Chord(values) => ResolvedSignal::Chord(values.clone()),
            RawSignalExpr::Slot(name) => ResolvedSignal::Slot(name.clone()),
            RawSignalExpr::Signal(name) => self.resolve_named_signal(name, scope, line, bpm)?,
            RawSignalExpr::VoicePitch => ResolvedSignal::VoicePitch,
            RawSignalExpr::VoiceAmp => ResolvedSignal::VoiceAmp,
            RawSignalExpr::Tap { post_bus, id } => ResolvedSignal::Tap {
                post_bus: *post_bus,
                id: *id,
            },
            RawSignalExpr::Slide { name, dir, target } => ResolvedSignal::Slide {
                recipe: self.resolve_slide(name, scope, line, bpm)?,
                dir: *dir,
                target: target.clone(),
            },
            RawSignalExpr::Neg(e) => {
                ResolvedSignal::Neg(Box::new(self.resolve_signal(e, scope, line, bpm)?))
            }
            RawSignalExpr::Db(e) => {
                ResolvedSignal::Db(Box::new(self.resolve_signal(e, scope, line, bpm)?))
            }
            RawSignalExpr::Add(a, b) => ResolvedSignal::Add(
                Box::new(self.resolve_signal(a, scope, line, bpm)?),
                Box::new(self.resolve_signal(b, scope, line, bpm)?),
            ),
            RawSignalExpr::Sub(a, b) => ResolvedSignal::Sub(
                Box::new(self.resolve_signal(a, scope, line, bpm)?),
                Box::new(self.resolve_signal(b, scope, line, bpm)?),
            ),
            RawSignalExpr::Mul(a, b) => ResolvedSignal::Mul(
                Box::new(self.resolve_signal(a, scope, line, bpm)?),
                Box::new(self.resolve_signal(b, scope, line, bpm)?),
            ),
            RawSignalExpr::Div(a, b) => ResolvedSignal::Div(
                Box::new(self.resolve_signal(a, scope, line, bpm)?),
                Box::new(self.resolve_signal(b, scope, line, bpm)?),
            ),
        })
    }

    fn resolve_named_signal(
        &self,
        name: &str,
        scope: Option<&Rc<LocalFrame>>,
        line: usize,
        bpm: f64,
    ) -> Result<ResolvedSignal> {
        let decl = self.signal_decl(name, line)?;
        let mut stack = Vec::new();
        let expanded = self.env.expand(&decl.value, decl.line, scope, &mut stack)?;
        reject_sentinels(&expanded, decl.line)?;
        let mut tokens = expanded.split_whitespace();
        let constructor = tokens
            .next()
            .ok_or_else(|| Error::at(decl.line, "empty signal declaration"))?;
        match constructor {
            "env" | "adsr" => Ok(ResolvedSignal::Env(parse_env(tokens, decl.line, bpm)?)),
            "lfo" => Ok(ResolvedSignal::Lfo(parse_lfo(tokens, decl.line, bpm)?)),
            "ramp" => Ok(ResolvedSignal::Ramp(parse_ramp(tokens, decl.line, bpm)?)),
            "slide" => Err(Error::at(
                line,
                format!("signal '~{}' is a slide; use '~{}<target'", name, name),
            )),
            other => Err(Error::at(
                decl.line,
                format!("unknown signal constructor '{}'", other),
            )),
        }
    }

    fn resolve_slide(
        &self,
        name: &str,
        scope: Option<&Rc<LocalFrame>>,
        line: usize,
        bpm: f64,
    ) -> Result<SlideRecipe> {
        let decl = self.signal_decl(name, line)?;
        let mut stack = Vec::new();
        let expanded = self.env.expand(&decl.value, decl.line, scope, &mut stack)?;
        reject_sentinels(&expanded, decl.line)?;
        let mut tokens = expanded.split_whitespace();
        let constructor = tokens
            .next()
            .ok_or_else(|| Error::at(decl.line, "empty signal declaration"))?;
        match constructor {
            "slide" => parse_slide(tokens, decl.line, bpm),
            "env" | "adsr" => Err(Error::at(
                line,
                format!("signal '~{}' is an envelope, not a slide", name),
            )),
            "lfo" => Err(Error::at(
                line,
                format!("signal '~{}' is an lfo, not a slide", name),
            )),
            "ramp" => Err(Error::at(
                line,
                format!("signal '~{}' is a ramp, not a slide", name),
            )),
            other => Err(Error::at(
                decl.line,
                format!("unknown signal constructor '{}'", other),
            )),
        }
    }

    fn signal_decl(&self, name: &str, line: usize) -> Result<&SignalDecl> {
        self.signals
            .get(name)
            .ok_or_else(|| Error::at(line, format!("undefined signal '~{}'", name)))
    }

    fn resolve_slots(
        &self,
        prefix: &str,
        references: &[String],
        kind: SeqKind,
        line: usize,
    ) -> Result<HashMap<String, SlotSeq>> {
        let mut map = HashMap::new();
        for reference in references {
            if map.contains_key(reference) {
                continue;
            }
            let full = format!("{}{}", prefix, reference);
            if !is_identifier(&full) {
                return Err(Error::at(line, format!("invalid slot name '{}'", full)));
            }
            let value = self
                .slots
                .get(&full)
                .ok_or_else(|| Error::at(line, format!("undefined slot '{}'", full)))?;
            let sequence = params::parse_slot_seq(value, kind, line)?;
            map.insert(reference.clone(), sequence);
        }
        Ok(map)
    }

    pub(crate) fn finish_with_progress(
        mut self,
        progress: &dyn RenderProgress,
        shutdown: &dyn Shutdown,
    ) -> Result<RenderOutcome> {
        let (sample_rate, channels, _bits) = self.env.output_settings(1)?;
        self.commit_pattern()?;

        let sr = sample_rate as f64;
        if uses_score_buses(&self.patterns, &self.buses) {
            let (bpm, bpm_line) = self.env.eval_number("bpm", None, 1)?;
            if !(bpm.is_finite() && bpm > 0.0) {
                return Err(Error::at(bpm_line, "bpm must be a finite positive number"));
            }
            let mut bus_templates = Vec::with_capacity(self.buses.len());
            for bus in &self.buses {
                let mut compiler = BlockCompiler::new_bus_block(&self, bus, bpm, sr);
                if let Some(tail) = &bus.tail {
                    let mut stack = Vec::new();
                    let expanded = self.env.expand(tail, bus.line, None, &mut stack)?;
                    let seconds = params::parse_duration_seconds(&expanded, bus.line, bpm)?;
                    if !(seconds.is_finite() && seconds >= 0.0) {
                        return Err(Error::at(
                            bus.line,
                            "bus tail must be a non-negative duration",
                        ));
                    }
                    compiler.tail = seconds;
                }
                let placeholder = Block {
                    line: bus.line,
                    name: bus.name.clone(),
                    body: bus.body.clone(),
                };
                compiler.compile(&placeholder)?;
                let template = compiler.finish()?;
                let empty_slots = HashMap::new();
                for signal in &template.post_bus.mods {
                    signal.validate_scalars_at(0, &empty_slots, bus.line)?;
                }
                if bus.name != "master" {
                    self.ever_sent_buses
                        .insert(bus.route.clone().unwrap_or_else(|| "master".to_string()));
                }
                for target in &template.post_bus.send_targets {
                    self.ever_sent_buses.insert(target.clone());
                }
                for name in &template.post_bus.bus_reads {
                    self.ever_read_buses.insert(name.clone());
                }
                bus_templates.push(template);
            }
            self.validate_buses(&bus_templates)?;
            let patterns = std::mem::take(&mut self.patterns);
            return render_with_buses(
                patterns,
                &self.buses,
                &bus_templates,
                sample_rate,
                channels,
                sr,
                progress,
                shutdown,
            );
        }

        render_patterns(
            self.patterns,
            sample_rate,
            channels,
            sr,
            progress,
            shutdown,
        )
    }
}
