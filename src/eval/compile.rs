//! Stack instrument block and `@NAME:` bus block compiler.

use std::collections::HashMap;
use std::rc::Rc;

use crate::builtin;
use crate::dsp::{self, collect_params, mod_or_default, CompileCtx, EnvEffect, ModId};
use crate::error::{Error, Result};
use crate::eval::evaluator::Evaluator;
use crate::eval::program::{BlockTemplate, DspNode, DspOp, DspTemplate, UnisonParams};
use crate::eval::scope::{parse_scalar, LocalFrame};
use crate::eval::signal::{uses_post_forbidden, ResolvedSignal};
use crate::eval::{reject_sentinels, SENTINEL_AMP, SENTINEL_PITCH};
use crate::params::{self, SeqKind};
use crate::score::{Block, BlockLine, BusBlock, TapMode, TapSuffix};
use crate::signal_expr::{self, RawSignalExpr};
use crate::util::{exact_int, is_identifier};

/// Compile a user-defined stack block or `@NAME:` bus block into a
/// [`BlockTemplate`] against a command's caller scope.
pub(crate) struct BlockCompiler<'a> {
    eval: &'a Evaluator,
    bpm: f64,
    sample_rate: f64,
    pub(crate) tail: f64,
    call_stack: Vec<String>,
    scope: Option<Rc<LocalFrame>>,
    nodes: Vec<DspNode>,
    mods: Vec<ResolvedSignal>,
    /// Sequence kind of each registered mod, parallel to `mods`.
    mod_kinds: Vec<SeqKind>,
    depth: i64,
    pre: DspTemplate,
    has_bus: bool,
    in_post: bool,
    unison: UnisonParams,
    line: usize,
    /// Number of stereo tap slots allocated in the current section.
    tap_count: usize,
    /// Pre-bus `mod` indices contributing to each tap slot.
    tap_env_sources: Vec<Vec<usize>>,
    /// `(feedback_slot, source_slot)` pairs for the current section.
    feedback_latches: Vec<(usize, usize)>,
    /// Per-scope `name -> write slot` map for feedback matching.
    last_write: HashMap<String, usize>,
    /// Per-scope `name -> (feedback_slot, first_line)` map.
    feedback_slots: HashMap<String, (usize, usize)>,
    /// Score-level buses read by `@NAME` lines in the current section.
    bus_reads: Vec<String>,
    /// `send to=@NAME` targets in the current section.
    send_targets: Vec<String>,
    /// Abstract compile-time stack of pre-bus `mod` sources, parallel to
    /// `depth`, used for voice-lifetime propagation.
    env_stack: Vec<Vec<usize>>,
    /// True for a top-level `@NAME:` bus block (starts post-bus at depth 1).
    is_bus_block: bool,
}

impl<'a> BlockCompiler<'a> {
    pub(crate) fn new(
        eval: &'a Evaluator,
        block: &Block,
        command_scope: Option<Rc<LocalFrame>>,
        bpm: f64,
        sample_rate: f64,
    ) -> Self {
        Self::with_mode(eval, block, command_scope, bpm, sample_rate, false)
    }

    /// A `@NAME:` bus block: compiled under post-bus rules, starting at depth 1.
    pub(crate) fn new_bus_block(
        eval: &'a Evaluator,
        block: &BusBlock,
        bpm: f64,
        sample_rate: f64,
    ) -> Self {
        let placeholder = Block {
            line: block.line,
            name: block.name.clone(),
            body: block.body.clone(),
        };
        let mut compiler = Self::with_mode(eval, &placeholder, None, bpm, sample_rate, true);
        compiler.line = block.line;
        compiler
    }

    fn with_mode(
        eval: &'a Evaluator,
        block: &Block,
        command_scope: Option<Rc<LocalFrame>>,
        bpm: f64,
        sample_rate: f64,
        is_bus_block: bool,
    ) -> Self {
        // The block base scope binds `$amp` and `$pitch` to the command's
        // synthetic voice tracks, shadowing any caller bindings.
        let amp = Rc::new(LocalFrame {
            name: "amp".to_string(),
            source: SENTINEL_AMP.to_string(),
            line: block.line,
            parent: command_scope,
        });
        let pitch = Rc::new(LocalFrame {
            name: "pitch".to_string(),
            source: SENTINEL_PITCH.to_string(),
            line: block.line,
            parent: Some(amp),
        });
        BlockCompiler {
            eval,
            bpm,
            sample_rate,
            tail: 10.0,
            call_stack: vec![block.name.clone()],
            scope: Some(pitch),
            nodes: Vec::new(),
            mods: Vec::new(),
            mod_kinds: Vec::new(),
            depth: if is_bus_block { 1 } else { 0 },
            pre: DspTemplate::default(),
            has_bus: is_bus_block,
            in_post: is_bus_block,
            unison: UnisonParams::default(),
            line: block.line,
            tap_count: 0,
            tap_env_sources: Vec::new(),
            feedback_latches: Vec::new(),
            last_write: HashMap::new(),
            feedback_slots: HashMap::new(),
            bus_reads: Vec::new(),
            send_targets: Vec::new(),
            env_stack: Vec::new(),
            is_bus_block,
        }
    }

    fn expand(&self, value: &str, line: usize) -> Result<String> {
        let mut stack = Vec::new();
        self.eval
            .env
            .expand(value, line, self.scope.as_ref(), &mut stack)
    }

    fn push_signal(&mut self, signal: ResolvedSignal, kind: SeqKind) -> usize {
        self.mods.push(signal);
        self.mod_kinds.push(kind);
        self.mods.len() - 1
    }

    /// Resolve, validate, and register a parsed raw signal.
    fn register_signal(&mut self, raw: RawSignalExpr, line: usize, kind: SeqKind) -> Result<ModId> {
        let signal = self
            .eval
            .resolve_signal(&raw, self.scope.as_ref(), line, self.bpm)?;
        self.check_taps(&signal, line)?;
        if self.in_post && uses_post_forbidden(&signal) {
            return Err(Error::at(
                line,
                "slots, envelopes, slides, and $pitch/$amp are not allowed after bus",
            ));
        }
        Ok(self.push_signal(signal, kind))
    }

    fn apply_effect(&mut self, need: i64, delta: i64, line: usize, kind_name: &str) -> Result<()> {
        if self.depth < need {
            return Err(Error::at(
                line,
                format!("stack underflow in '{}'", kind_name),
            ));
        }
        self.depth += delta;
        Ok(())
    }

    pub(crate) fn compile(&mut self, block: &Block) -> Result<()> {
        self.compile_body(block)
    }

    fn compile_body(&mut self, block: &Block) -> Result<()> {
        for item in &block.body {
            match item {
                BlockLine::Assign { line, assignments } => {
                    for (name, value) in assignments {
                        self.scope = Some(Rc::new(LocalFrame {
                            name: name.clone(),
                            source: value.clone(),
                            line: *line,
                            parent: self.scope.take(),
                        }));
                    }
                }
                BlockLine::Word {
                    line,
                    word,
                    params,
                    tap,
                } => {
                    if word == "bus" && tap.is_some() {
                        return Err(Error::at(*line, "'bus' cannot carry a tap suffix"));
                    }
                    self.compile_word(word, params, *line)?;
                    self.apply_tap(tap, *line)?;
                }
                BlockLine::SignalPush { line, expr, tap } => {
                    self.compile_signal_push(expr, *line)?;
                    self.apply_tap(tap, *line)?;
                }
                BlockLine::FeedbackPush { line, name, tap } => {
                    self.compile_feedback(name, *line)?;
                    self.apply_tap(tap, *line)?;
                }
                BlockLine::BusRead { line, name, tap } => {
                    self.compile_bus_read(name, *line)?;
                    self.apply_tap(tap, *line)?;
                }
            }
        }
        Ok(())
    }

    /// Bind a trailing tap suffix: allocate a fresh write-once slot, emit the
    /// write, and install the tap sentinel for subsequent lines.
    fn apply_tap(&mut self, tap: &Option<TapSuffix>, line: usize) -> Result<()> {
        let Some(tap) = tap else {
            return Ok(());
        };
        let id = self.tap_count;
        self.tap_count += 1;
        let pop = tap.mode == TapMode::Pop;
        self.apply_effect(1, if pop { -1 } else { 0 }, line, "tap")?;
        self.push_node(DspOp::WriteTap { id, pop }, line);
        self.last_write.insert(tap.name.clone(), id);
        let sentinel = format!("\u{1}t{}:{};", if self.in_post { 1 } else { 0 }, id);
        self.scope = Some(Rc::new(LocalFrame {
            name: tap.name.clone(),
            source: sentinel,
            line,
            parent: self.scope.take(),
        }));
        Ok(())
    }

    /// Push a `$...` / `~...` signal-expression line.
    fn compile_signal_push(&mut self, expr: &str, line: usize) -> Result<()> {
        let expanded = self.expand(expr, line)?;
        let raw = signal_expr::parse_signal_expr(&expanded, false, line)?;
        if let RawSignalExpr::Tap { post_bus, id } = raw {
            if self.in_post && !post_bus {
                return Err(Error::at(
                    line,
                    "pre-bus signal taps are not allowed after bus",
                ));
            }
            if id >= self.tap_count {
                return Err(Error::at(line, "unknown signal tap"));
            }
            self.apply_effect(0, 1, line, "signal push")?;
            self.push_node(DspOp::ReadTap(id), line);
            return Ok(());
        }
        let signal = self
            .eval
            .resolve_signal(&raw, self.scope.as_ref(), line, self.bpm)?;
        self.check_taps(&signal, line)?;
        if self.in_post && uses_post_forbidden(&signal) {
            return Err(Error::at(
                line,
                "slots, envelopes, slides, and $pitch/$amp are not allowed after bus",
            ));
        }
        let index = self.push_signal(signal, SeqKind::Numeric);
        self.apply_effect(0, 1, line, "signal push")?;
        self.push_node(DspOp::PushSignal(index), line);
        Ok(())
    }

    /// Push the previous sample of tap `name` (`<name`).
    fn compile_feedback(&mut self, name: &str, line: usize) -> Result<()> {
        let fb_id = match self.feedback_slots.get(name) {
            Some(&(id, _)) => id,
            None => {
                let id = self.tap_count;
                self.tap_count += 1;
                self.feedback_slots.insert(name.to_string(), (id, line));
                id
            }
        };
        self.apply_effect(0, 1, line, "feedback push")?;
        self.push_node(DspOp::ReadTap(fb_id), line);
        Ok(())
    }

    /// Push the score-level bus `@name` onto the stack.
    fn compile_bus_read(&mut self, name: &str, line: usize) -> Result<()> {
        if name == "master" {
            return Err(Error::at(line, "'@master' cannot be read as a signal"));
        }
        let index = match self.bus_reads.iter().position(|bus| bus == name) {
            Some(index) => index,
            None => {
                self.bus_reads.push(name.to_string());
                self.bus_reads.len() - 1
            }
        };
        self.apply_effect(0, 1, line, "bus read")?;
        self.push_node(DspOp::ReadBus(index), line);
        Ok(())
    }

    /// Validate tap references and reject pre-bus taps after `bus`.
    fn check_taps(&self, signal: &ResolvedSignal, line: usize) -> Result<()> {
        match signal {
            ResolvedSignal::Tap { post_bus, id } => {
                if self.in_post && !post_bus {
                    return Err(Error::at(
                        line,
                        "pre-bus signal taps are not allowed after bus",
                    ));
                }
                if *id >= self.tap_count {
                    return Err(Error::at(line, "unknown signal tap"));
                }
            }
            ResolvedSignal::Neg(e) => self.check_taps(e, line)?,
            ResolvedSignal::Db(e) => self.check_taps(e, line)?,
            ResolvedSignal::Add(a, b)
            | ResolvedSignal::Sub(a, b)
            | ResolvedSignal::Mul(a, b)
            | ResolvedSignal::Div(a, b) => {
                self.check_taps(a, line)?;
                self.check_taps(b, line)?;
            }
            _ => {}
        }
        Ok(())
    }

    /// Match every feedback slot allocated in this scope against a write.
    fn finish_scope(&mut self) -> Result<()> {
        let slots = std::mem::take(&mut self.feedback_slots);
        for (name, (fb_id, line)) in slots {
            match self.last_write.get(&name) {
                Some(&src_id) => self.feedback_latches.push((fb_id, src_id)),
                None => {
                    return Err(Error::at(
                        line,
                        format!(
                            "feedback '<{}' has no matching '>{}' or '>>{}' in this section",
                            name, name, name
                        ),
                    ))
                }
            }
        }
        Ok(())
    }

    fn compile_word(&mut self, word: &str, params: &[(String, String)], line: usize) -> Result<()> {
        // Block-calls-block: inline a subroutine against the caller's stack.
        if let Some(block) = self.eval.blocks.get(word) {
            if self.call_stack.iter().any(|name| name == word) {
                let mut chain = self.call_stack.clone();
                chain.push(word.to_string());
                return Err(Error::at(
                    line,
                    format!("recursive block call: {}", chain.join(" -> ")),
                ));
            }
            if block_contains_bus(block) {
                return Err(Error::at(
                    line,
                    format!(
                        "block '{}' contains 'bus' and cannot be called from a block",
                        word
                    ),
                ));
            }
            let outer_scope = self.scope.clone();
            let outer_writes = std::mem::take(&mut self.last_write);
            let outer_slots = std::mem::take(&mut self.feedback_slots);
            let mut child = outer_scope.clone();
            for (name, value) in params {
                builtin::check_local_binding(name, line)?;
                child = Some(Rc::new(LocalFrame {
                    name: name.clone(),
                    source: value.clone(),
                    line,
                    parent: child,
                }));
            }
            self.scope = child;
            self.call_stack.push(word.to_string());
            let result = self.compile_body(block).and_then(|_| self.finish_scope());
            self.call_stack.pop();
            self.scope = outer_scope;
            self.last_write = outer_writes;
            self.feedback_slots = outer_slots;
            return result;
        }
        self.compile_builtin(word, params, line)
    }

    fn compile_builtin(
        &mut self,
        word: &str,
        params: &[(String, String)],
        line: usize,
    ) -> Result<()> {
        match word {
            "dup" => {
                collect_params(params, &[], line)?;
                self.apply_effect(1, 1, line, word)?;
                self.push_node(DspOp::Dup, line);
            }
            "drop" => {
                collect_params(params, &[], line)?;
                self.apply_effect(1, -1, line, word)?;
                self.push_node(DspOp::Drop, line);
            }
            "swap" => {
                collect_params(params, &[], line)?;
                self.apply_effect(2, 0, line, word)?;
                self.push_node(DspOp::Swap, line);
            }
            "over" => {
                collect_params(params, &[], line)?;
                self.apply_effect(2, 1, line, word)?;
                self.push_node(DspOp::Over, line);
            }
            "rot" => {
                collect_params(params, &[], line)?;
                self.apply_effect(3, 0, line, word)?;
                self.push_node(DspOp::Rot, line);
            }
            "add" | "sub" | "mul" => {
                collect_params(params, &[], line)?;
                self.apply_effect(2, -1, line, word)?;
                let op = match word {
                    "add" => DspOp::Add,
                    "sub" => DspOp::Sub,
                    _ => DspOp::Mul,
                };
                self.push_node(op, line);
            }
            "mix" => {
                let map = collect_params(params, &["balance"], line)?;
                self.apply_effect(2, -1, line, word)?;
                let balance = mod_or_default(self, &map, "balance", 0.5, line, false)?;
                self.push_node(DspOp::Mix { balance }, line);
            }
            "gain" => {
                let map = collect_params(params, &["level"], line)?;
                self.apply_effect(1, 0, line, word)?;
                let level = match map.get("level") {
                    Some(value) => self.mod_amp(value, line)?,
                    None if self.in_post => {
                        self.push_signal(ResolvedSignal::Num(1.0), SeqKind::Numeric)
                    }
                    None => self.push_signal(ResolvedSignal::VoiceAmp, SeqKind::Amp),
                };
                self.push_node(DspOp::Gain { level }, line);
            }
            "send" => self.compile_send(params, line)?,
            "bus" => self.compile_bus(params, line)?,
            other => match dsp::compile_block(other, params, line, self) {
                Some(result) => {
                    let spec = result?;
                    let (need, delta) = spec.stack_effect();
                    self.apply_effect(need, delta, line, other)?;
                    self.push_node(DspOp::Block(spec), line);
                }
                None => return Err(Error::at(line, format!("unknown block word '{}'", other))),
            },
        }
        Ok(())
    }

    fn merge_top_two_envs(&mut self) {
        let b = self.env_stack.pop().unwrap_or_default();
        let a = self.env_stack.pop().unwrap_or_default();
        let mut union = a;
        for item in b {
            if !union.contains(&item) {
                union.push(item);
            }
        }
        self.env_stack.push(union);
    }

    fn push_node(&mut self, op: DspOp, line: usize) {
        match &op {
            DspOp::Dup => {
                let top = self.env_stack.last().cloned().unwrap_or_default();
                self.env_stack.push(top);
            }
            DspOp::Drop => {
                self.env_stack.pop();
            }
            DspOp::Swap => {
                let n = self.env_stack.len();
                if n >= 2 {
                    self.env_stack.swap(n - 1, n - 2);
                }
            }
            DspOp::Over => {
                let n = self.env_stack.len();
                if n >= 2 {
                    let value = self.env_stack[n - 2].clone();
                    self.env_stack.push(value);
                }
            }
            DspOp::Rot => {
                let n = self.env_stack.len();
                if n >= 3 {
                    let a = self.env_stack.remove(n - 3);
                    self.env_stack.push(a);
                }
            }
            DspOp::Add | DspOp::Sub | DspOp::Mul | DspOp::Mix { .. } => {
                self.merge_top_two_envs();
            }
            DspOp::PushSignal(index) => self.env_stack.push(vec![*index]),
            DspOp::ReadTap(id) => {
                let value = self.tap_env_sources.get(*id).cloned().unwrap_or_default();
                self.env_stack.push(value);
            }
            DspOp::WriteTap { id, pop } => {
                let top = self.env_stack.last().cloned().unwrap_or_default();
                if self.tap_env_sources.len() <= *id {
                    self.tap_env_sources.resize(id + 1, Vec::new());
                }
                self.tap_env_sources[*id] = top;
                if *pop {
                    self.env_stack.pop();
                }
            }
            DspOp::ReadBus(_) => self.env_stack.push(Vec::new()),
            DspOp::Block(spec) => match spec.env_effect() {
                EnvEffect::Preserve => {}
                EnvEffect::PushEmpty => self.env_stack.push(Vec::new()),
                EnvEffect::ReplaceEmpty => {
                    self.env_stack.pop();
                    self.env_stack.push(Vec::new());
                }
                EnvEffect::MergeTwo => self.merge_top_two_envs(),
                EnvEffect::SplitOne => {
                    let top = self.env_stack.last().cloned().unwrap_or_default();
                    self.env_stack.push(top);
                }
            },
            DspOp::Gain { .. } | DspOp::Send { .. } => {}
        }
        self.nodes.push(DspNode { op, line });
    }

    fn compile_send(&mut self, params: &[(String, String)], line: usize) -> Result<()> {
        if !self.in_post {
            return Err(Error::at(
                line,
                "'send' is only allowed after bus or inside a '@bus' block",
            ));
        }
        let map = collect_params(params, &["to", "level"], line)?;
        self.apply_effect(1, 0, line, "send")?;
        let to = map
            .get("to")
            .ok_or_else(|| Error::at(line, "send requires a 'to' parameter"))?;
        let expanded = self.expand_plain(to, line)?;
        let name = expanded
            .strip_prefix('@')
            .ok_or_else(|| Error::at(line, "send target must have the form '@NAME'"))?;
        if !is_identifier(name) {
            return Err(Error::at(
                line,
                format!("invalid send target '{}'", expanded),
            ));
        }
        let target = match self.send_targets.iter().position(|bus| bus == name) {
            Some(index) => index,
            None => {
                self.send_targets.push(name.to_string());
                self.send_targets.len() - 1
            }
        };
        let level = mod_or_default(self, &map, "level", 1.0, line, false)?;
        self.push_node(DspOp::Send { target, level }, line);
        Ok(())
    }

    fn compile_bus(&mut self, params: &[(String, String)], line: usize) -> Result<()> {
        if self.is_bus_block {
            return Err(Error::at(
                line,
                "'bus' is not allowed inside a '@bus' block",
            ));
        }
        let map = collect_params(
            params,
            &["unison", "detune", "spread", "phase", "transpose", "tail"],
            line,
        )?;
        if self.in_post {
            return Err(Error::at(line, "a block may contain only one 'bus'"));
        }
        if self.call_stack.len() > 1 {
            return Err(Error::at(
                line,
                "'bus' is not allowed inside a block called from another block",
            ));
        }
        if self.depth != 1 {
            return Err(Error::at(
                line,
                "'bus' requires exactly one signal on the stack",
            ));
        }
        let count = match map.get("unison") {
            Some(value) => self.integer(value, line)?,
            None => 1,
        };
        if !(1..=16).contains(&count) {
            return Err(Error::at(line, "bus unison must be within [1, 16]"));
        }
        let detune = match map.get("detune") {
            Some(value) => self.scalar(value, line)?,
            None => 0.0,
        };
        if !(detune.is_finite() && detune >= 0.0) {
            return Err(Error::at(
                line,
                "bus detune must be a finite non-negative number",
            ));
        }
        let spread = match map.get("spread") {
            Some(value) => self.scalar(value, line)?,
            None => 0.0,
        };
        if !(spread.is_finite() && (-1.0..=1.0).contains(&spread)) {
            return Err(Error::at(line, "bus spread must be within [-1, 1]"));
        }
        let phase = match map.get("phase") {
            Some(value) => self.scalar(value, line)?,
            None => 0.0,
        };
        let transpose = match map.get("transpose") {
            Some(value) => self.scalar(value, line)?,
            None => 0.0,
        };
        if let Some(value) = map.get("tail") {
            let tail = self.duration(value, line)?;
            if !(tail.is_finite() && tail >= 0.0) {
                return Err(Error::at(line, "bus tail must be a non-negative duration"));
            }
            self.tail = tail;
        }
        self.unison = UnisonParams {
            count: count as usize,
            detune,
            spread,
            phase,
            transpose,
        };
        self.finish_scope()?;
        self.pre = self.take_section();
        self.last_write.clear();
        self.env_stack.clear();
        self.has_bus = true;
        self.in_post = true;
        self.depth = 1;
        Ok(())
    }

    fn take_section(&mut self) -> DspTemplate {
        self.tap_env_sources.resize(self.tap_count, Vec::new());
        let tap_count = self.tap_count;
        self.tap_count = 0;
        DspTemplate {
            nodes: std::mem::take(&mut self.nodes),
            mods: std::mem::take(&mut self.mods),
            mod_kinds: std::mem::take(&mut self.mod_kinds),
            tap_count,
            feedback_latches: std::mem::take(&mut self.feedback_latches),
            bus_reads: std::mem::take(&mut self.bus_reads),
            send_targets: std::mem::take(&mut self.send_targets),
            tap_env_sources: std::mem::take(&mut self.tap_env_sources),
        }
    }

    pub(crate) fn finish(mut self) -> Result<BlockTemplate> {
        self.finish_scope()?;
        if self.has_bus {
            if !self.in_post {
                return Err(Error::at(
                    self.line,
                    "a bus block must have a post-bus section",
                ));
            }
            if self.depth != 1 {
                return Err(Error::at(
                    self.line,
                    "the post-bus section must leave exactly one signal on the stack",
                ));
            }
            let post_bus = self.take_section();
            Ok(BlockTemplate {
                pre_bus: self.pre,
                post_bus,
                has_bus: true,
                unison: self.unison,
                tail: self.tail,
            })
        } else {
            if self.depth != 1 {
                return Err(Error::at(
                    self.line,
                    "a voice block must leave exactly one signal on the stack",
                ));
            }
            let pre_bus = self.take_section();
            Ok(BlockTemplate {
                pre_bus,
                post_bus: DspTemplate::default(),
                has_bus: false,
                unison: UnisonParams::default(),
                tail: self.tail,
            })
        }
    }
}

impl CompileCtx for BlockCompiler<'_> {
    fn sample_rate(&self) -> f64 {
        self.sample_rate
    }

    fn bpm(&self) -> f64 {
        self.bpm
    }

    fn in_post(&self) -> bool {
        self.in_post
    }

    fn node_index(&self) -> u64 {
        self.nodes.len() as u64
    }

    fn require_stack(&self, need: i64, line: usize, name: &str) -> Result<()> {
        if self.depth < need {
            return Err(Error::at(line, format!("stack underflow in '{}'", name)));
        }
        Ok(())
    }

    fn expand_plain(&self, value: &str, line: usize) -> Result<String> {
        let expanded = self.expand(value, line)?;
        reject_sentinels(&expanded, line)?;
        Ok(expanded)
    }

    fn parse_scalar(&self, expanded: &str, line: usize) -> Result<f64> {
        parse_scalar(expanded, line)
    }

    fn scalar(&self, value: &str, line: usize) -> Result<f64> {
        let expanded = self.expand_plain(value, line)?;
        parse_scalar(&expanded, line)
    }

    fn integer(&self, value: &str, line: usize) -> Result<i64> {
        let value = self.scalar(value, line)?;
        exact_int(value).ok_or_else(|| Error::at(line, "expected an exact integer"))
    }

    fn duration(&self, value: &str, line: usize) -> Result<f64> {
        let expanded = self.expand_plain(value, line)?;
        params::parse_duration_seconds(&expanded, line, self.bpm)
    }

    fn expand_raw(&self, value: &str, line: usize) -> Result<String> {
        self.expand(value, line)
    }

    fn mod_signal(&mut self, value: &str, line: usize, allow_notes: bool) -> Result<ModId> {
        let expanded = self.expand(value, line)?;
        let raw = signal_expr::parse_signal_expr(&expanded, allow_notes, line)?;
        self.register_signal(raw, line, SeqKind::Numeric)
    }

    fn mod_duration(&mut self, value: &str, line: usize) -> Result<ModId> {
        let expanded = self.expand(value, line)?;
        let raw = signal_expr::parse_duration_signal_expr(&expanded, self.bpm, line)?;
        self.register_signal(raw, line, SeqKind::Duration)
    }

    fn mod_amp(&mut self, value: &str, line: usize) -> Result<ModId> {
        let expanded = self.expand(value, line)?;
        let raw = signal_expr::parse_signal_expr(&expanded, false, line)?;
        self.register_signal(raw, line, SeqKind::Amp)
    }

    fn const_mod_value(&self, id: ModId) -> Option<f64> {
        fold_const_signal(self.mods.get(id)?)
    }

    fn const_mod(&mut self, value: f64) -> ModId {
        self.push_signal(ResolvedSignal::Num(value), SeqKind::Numeric)
    }

    fn default_voice_pitch(&mut self, line: usize) -> Result<ModId> {
        if self.in_post {
            Err(Error::at(line, "osc pitch is required after bus"))
        } else {
            Ok(self.push_signal(ResolvedSignal::VoicePitch, SeqKind::Numeric))
        }
    }
}

/// Constant-fold a resolved signal containing only numeric literals and
/// arithmetic, returning `None` for anything dynamic or non-finite.
fn fold_const_signal(signal: &ResolvedSignal) -> Option<f64> {
    let value = fold_const_inner(signal)?;
    value.is_finite().then_some(value)
}

fn fold_const_inner(signal: &ResolvedSignal) -> Option<f64> {
    match signal {
        ResolvedSignal::Num(n) => Some(*n),
        ResolvedSignal::Neg(e) => Some(-fold_const_inner(e)?),
        ResolvedSignal::Db(e) => {
            let value = fold_const_inner(e)?;
            let lin = 10f64.powf(value / 20.0);
            (value.is_finite() && lin.is_finite()).then_some(lin)
        }
        ResolvedSignal::Add(a, b) => Some(fold_const_inner(a)? + fold_const_inner(b)?),
        ResolvedSignal::Sub(a, b) => Some(fold_const_inner(a)? - fold_const_inner(b)?),
        ResolvedSignal::Mul(a, b) => Some(fold_const_inner(a)? * fold_const_inner(b)?),
        ResolvedSignal::Div(a, b) => {
            let divisor = fold_const_inner(b)?;
            if divisor == 0.0 {
                None
            } else {
                Some(fold_const_inner(a)? / divisor)
            }
        }
        _ => None,
    }
}

/// True when a block body invokes `bus`.
fn block_contains_bus(block: &Block) -> bool {
    block
        .body
        .iter()
        .any(|line| matches!(line, BlockLine::Word { word, .. } if word == "bus"))
}
