//! Score evaluation: slot state, timing, sine synthesis and mixing.

use std::collections::HashMap;
use std::rc::Rc;

use crate::builtin;
use crate::error::{Error, Result};
use crate::expr::{self, Expr};
use crate::params::{self, DurationSpec, PitchSpec, SeqKind, SlotSeq, StepExpr};
use crate::scale::{self, degree_to_midi, Scale};
use crate::score::{self, Command, Item, Statement};
use crate::util::{exact_int, is_identifier_byte};

/// The result of rendering a score.
#[derive(Debug)]
pub struct Render {
    /// Mono float samples in `[-1.0, 1.0]`.
    pub samples: Vec<f64>,
    pub sample_rate: u32,
    pub channels: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unit {
    Beats,
    Seconds,
}

/// One command's parsed, slot-resolved recipe.
///
/// Preparing a command validates it and captures everything needed to render it
/// (the scale, root, mode, slot values, tempo, and audio settings are all
/// resolved here). Keeping the recipe lets the command be materialized for any
/// note count, which is how a command shorter than its pattern cycles its
/// sequences to fill the pattern's duration.
#[derive(Debug)]
struct CommandRecipe {
    line: usize,
    pitch: Option<PitchSpec>,
    degree: Option<StepExpr>,
    transpose: StepExpr,
    amp: Expr,
    duration: DurationSpec,
    pitch_map: HashMap<String, SlotSeq>,
    degree_map: HashMap<String, SlotSeq>,
    transpose_map: HashMap<String, SlotSeq>,
    amp_map: HashMap<String, SlotSeq>,
    duration_map: HashMap<String, SlotSeq>,
    root: f64,
    scale_offsets: Vec<u32>,
    step_seconds: f64,
    samples_per_step: f64,
}

/// Per-note values materialized for one command.
#[derive(Debug)]
struct CommandValues {
    pitch_steps: Vec<Option<f64>>,
    amp_steps: Vec<f64>,
    /// Sample index where each note starts; length `notes + 1`. Boundaries are
    /// cumulative, so a note may span zero samples when a strictly positive
    /// duration rounds away at the current sample rate.
    boundaries: Vec<usize>,
    /// The command's exact logical duration in seconds (the sum of its note
    /// durations multiplied by the captured step duration).
    logical_duration: f64,
}

#[derive(Debug)]
struct PreparedCommand {
    recipe: CommandRecipe,
    values: CommandValues,
}

/// One committed pattern: commands that all start at the same pattern time.
struct Pattern {
    commands: Vec<PreparedCommand>,
    /// The pattern's exact logical duration (the maximum command duration).
    logical_duration: f64,
    /// The rendered buffer length (the longest command's final boundary);
    /// shorter commands cycle to fill it and are clipped at this length.
    rendered_len: usize,
}

/// A global variable binding: unevaluated source text and its source line.
#[derive(Debug, Clone)]
struct GlobalBinding {
    source: String,
    line: usize,
}

/// One command-local binding. The captured scope is `parent`, the chain that
/// was visible immediately before this binding was installed, so a binding's
/// RHS never sees itself.
#[derive(Debug)]
struct LocalFrame {
    name: String,
    source: String,
    line: usize,
    parent: Option<Rc<LocalFrame>>,
}

/// A binding identity used for cycle detection. A local binding is identified
/// by its frame address so that a command-local override and the global binding
/// it shadows are distinct.
#[derive(Clone, PartialEq, Eq)]
enum VarKey {
    Local(*const LocalFrame),
    Global(String),
}

/// One frame of an active variable expansion, kept for cycle detection and
/// evaluation backtraces.
struct VarFrame {
    key: VarKey,
    name: String,
    line: usize,
}

/// A variable resolved through a scope chain, ready to be expanded.
struct FoundVar {
    key: VarKey,
    source: String,
    line: usize,
    captured: Option<Rc<LocalFrame>>,
}

struct Evaluator {
    slots: HashMap<String, String>,
    /// All global bindings, keyed by name and mutated as the score is read.
    globals: HashMap<String, GlobalBinding>,
    sample_rate: u32,
    channels: u16,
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
}

impl CommandRecipe {
    /// Evaluate the recipe for `note_count` notes.
    ///
    /// Sequences and expressions are read at each step index, so a count larger
    /// than the natural one cycles slot-backed sequences and holds `|`-marked
    /// ones. Boundaries are cumulative logical durations rounded once per note,
    /// so fractional durations never accumulate per-note rounding drift.
    fn materialize(&self, note_count: usize) -> Result<CommandValues> {
        let line = self.line;

        // Base MIDI pitch per step, before transpose. `None` is a rest.
        let mut base_steps = Vec::with_capacity(note_count);
        for step in 0..note_count {
            let value = if let Some(degree) = &self.degree {
                let resolve = |name: &str| self.degree_map.get(name).and_then(|s| s.at(step));
                match degree.eval(line, &resolve)? {
                    None => None,
                    Some(value) => {
                        let integer = exact_int(value).ok_or_else(|| {
                            Error::at(
                                line,
                                "degree must be an integer within the exactly representable range",
                            )
                        })?;
                        Some(degree_to_midi(&self.scale_offsets, self.root, integer, 0.0))
                    }
                }
            } else {
                match &self.pitch {
                    None => Some(69.0),
                    Some(PitchSpec::Rest) => None,
                    Some(PitchSpec::Expr { base, offset }) => {
                        let resolve =
                            |name: &str| self.pitch_map.get(name).and_then(|s| s.at(step));
                        expr::eval(offset, line, &resolve)?.map(|offset| base + offset)
                    }
                }
            };
            base_steps.push(value);
        }

        let mut transpose_steps = Vec::with_capacity(note_count);
        for step in 0..note_count {
            let resolve = |name: &str| self.transpose_map.get(name).and_then(|s| s.at(step));
            transpose_steps.push(self.transpose.eval(line, &resolve)?);
        }

        // A rest in either the pitch source or the transpose is a rest.
        let mut pitch_steps = Vec::with_capacity(note_count);
        for step in 0..note_count {
            let value = match (base_steps[step], transpose_steps[step]) {
                (Some(base), Some(offset)) => Some(base + offset),
                _ => None,
            };
            pitch_steps.push(value);
        }

        let mut amp_steps = Vec::with_capacity(note_count);
        for step in 0..note_count {
            let resolve = |name: &str| self.amp_map.get(name).and_then(|s| s.at(step));
            amp_steps.push(expr::eval(&self.amp, line, &resolve)?.unwrap_or(0.0));
        }

        // Each note carries a strictly positive duration multiplier of the
        // command's captured `step`. A rest, or a non-finite or non-positive
        // value, is a compilation error; durations are never clipped or
        // normalized.
        let mut duration_steps = Vec::with_capacity(note_count);
        for step in 0..note_count {
            let resolve = |name: &str| self.duration_map.get(name).and_then(|s| s.at(step));
            let value = self.duration.eval(line, &resolve)?;
            if !(value.is_finite() && value > 0.0) {
                return Err(Error::at(
                    line,
                    "duration must be a finite positive multiplier",
                ));
            }
            duration_steps.push(value);
        }

        let mut cumulative = 0.0f64;
        let mut boundaries = Vec::with_capacity(note_count + 1);
        boundaries.push(to_sample_index(0.0, line)?);
        for duration in &duration_steps {
            cumulative += duration;
            boundaries.push(to_sample_index(cumulative * self.samples_per_step, line)?);
        }
        let logical_duration = cumulative * self.step_seconds;
        if !logical_duration.is_finite() {
            return Err(Error::at(line, "invalid command duration"));
        }

        // Validate derived pitches up front so a malformed command in a
        // discarded pre-selection section still fails, and so synthesis itself
        // cannot fail.
        for midi in pitch_steps.iter().flatten() {
            if !midi.is_finite() {
                return Err(Error::at(line, "pitch produced an invalid MIDI value"));
            }
        }

        Ok(CommandValues {
            pitch_steps,
            amp_steps,
            boundaries,
            logical_duration,
        })
    }

    /// Materialize enough notes to reach `pattern_samples`, cycling the
    /// command's sequences and clipping (during synthesis) any overshoot.
    fn fill(&self, pattern_samples: usize) -> Result<CommandValues> {
        let note_count = self.fill_note_count(pattern_samples)?;
        self.materialize(note_count)
    }

    /// The smallest note count whose final boundary is at least
    /// `pattern_samples`.
    fn fill_note_count(&self, pattern_samples: usize) -> Result<usize> {
        let mut cumulative = 0.0f64;
        let mut count = 0usize;
        while to_sample_index(cumulative * self.samples_per_step, self.line)? < pattern_samples {
            let resolve = |name: &str| self.duration_map.get(name).and_then(|s| s.at(count));
            let value = self.duration.eval(self.line, &resolve)?;
            if !(value.is_finite() && value > 0.0) {
                return Err(Error::at(
                    self.line,
                    "duration must be a finite positive multiplier",
                ));
            }
            cumulative += value;
            count += 1;
        }
        Ok(count)
    }
}

impl Evaluator {
    fn new() -> Self {
        Evaluator {
            slots: HashMap::new(),
            globals: HashMap::new(),
            sample_rate: 48000,
            channels: 2,
            seen_music: false,
            declared_sample_rate: false,
            declared_channels: false,
            declared_bits: false,
            pending: Vec::new(),
            pending_duration: 0.0,
            pattern_open: false,
            patterns: Vec::new(),
        }
    }

    fn exec_item(&mut self, item: &Item) -> Result<()> {
        match item {
            Item::Separator => {
                self.commit_pattern()?;
                Ok(())
            }
            Item::SelectionStart => {
                // Commit the open pattern, then discard every pattern collected
                // so far: the goalpost moves forward. Score state is untouched.
                self.commit_pattern()?;
                self.patterns.clear();
                Ok(())
            }
            Item::SelectionEnd => {
                self.commit_pattern()?;
                Ok(())
            }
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
            Statement::Command(command) => {
                self.seen_music = true;
                self.pattern_open = true;
                let prepared = self.prepare_command(command)?;
                self.pending_duration = self.pending_duration.max(prepared.values.logical_duration);
                self.pending.push(prepared);
                Ok(())
            }
        }
    }

    /// Commit the open pattern into the selected-pattern list and clear it.
    ///
    /// A no-op when no pattern is open, so repeated separators add no time and
    /// create no empty patterns. Whether the committed pattern is ultimately
    /// rendered depends only on later selection markers; a `/` clears the list.
    fn commit_pattern(&mut self) -> Result<()> {
        if !self.pattern_open {
            return Ok(());
        }
        let mut commands = std::mem::take(&mut self.pending);
        let rendered_len = commands
            .iter()
            .map(|command| command.values.boundaries.last().copied().unwrap_or(0))
            .max()
            .unwrap_or(0);

        // The pattern's duration is the longest command's, so every command
        // that ended earlier cycles its sequences until it reaches that
        // duration. The final note may overshoot the pattern end; synthesis is
        // clipped to `rendered_len`.
        for command in &mut commands {
            let natural_len = command.values.boundaries.last().copied().unwrap_or(0);
            if natural_len < rendered_len {
                let filled = command.recipe.fill(rendered_len)?;
                command.values = filled;
            }
        }

        self.patterns.push(Pattern {
            commands,
            logical_duration: self.pending_duration,
            rendered_len,
        });
        self.pending_duration = 0.0;
        self.pattern_open = false;
        Ok(())
    }

    /// Bind a global `NAME=VALUE`, enforcing scope policy and the one-shot
    /// output-setting rules. The RHS is stored unevaluated; later bindings on
    /// the same line replace earlier ones.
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
        self.globals.insert(
            name.to_string(),
            GlobalBinding {
                source: value.to_string(),
                line,
            },
        );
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

    // --- Variable scopes and expansion ---

    /// Resolve `name` through `locals` (most recent first) and then the current
    /// global scope. Global bindings are dynamic: their captured scope is the
    /// locals that were visible at the use site.
    fn lookup_var(&self, name: &str, locals: Option<&Rc<LocalFrame>>) -> Option<FoundVar> {
        let mut frame = locals.cloned();
        while let Some(current) = frame {
            if current.name == name {
                return Some(FoundVar {
                    key: VarKey::Local(Rc::as_ptr(&current)),
                    source: current.source.clone(),
                    line: current.line,
                    captured: current.parent.clone(),
                });
            }
            frame = current.parent.clone();
        }
        self.globals.get(name).map(|global| FoundVar {
            key: VarKey::Global(name.to_string()),
            source: global.source.clone(),
            line: global.line,
            captured: locals.cloned(),
        })
    }

    /// The expanded source of a binding visible from `locals`, or `None` when
    /// the name is unbound. Expansion errors carry a backtrace.
    fn binding_source(
        &self,
        name: &str,
        locals: Option<&Rc<LocalFrame>>,
    ) -> Result<Option<(String, usize)>> {
        let Some(found) = self.lookup_var(name, locals) else {
            return Ok(None);
        };
        let mut stack = vec![VarFrame {
            key: found.key,
            name: name.to_string(),
            line: found.line,
        }];
        let expanded = self.expand(
            &found.source,
            found.line,
            found.captured.as_ref(),
            &mut stack,
        )?;
        Ok(Some((expanded, found.line)))
    }

    /// Recursively expand `$NAME` references in `source` into their stored
    /// source text, leaving `&SLOT` operands untouched. A variable's stored
    /// text is expanded in its own captured scope, so command-local overrides
    /// see the value they shadow while global bindings resolve dynamically.
    fn expand(
        &self,
        source: &str,
        use_line: usize,
        locals: Option<&Rc<LocalFrame>>,
        stack: &mut Vec<VarFrame>,
    ) -> Result<String> {
        let bytes = source.as_bytes();
        let mut out = String::with_capacity(source.len());
        let mut pos = 0;
        while pos < bytes.len() {
            if bytes[pos] != b'$' {
                let ch = source[pos..].chars().next().expect("valid utf-8");
                out.push(ch);
                pos += ch.len_utf8();
                continue;
            }
            let start = pos + 1;
            let mut end = start;
            while end < bytes.len() && is_identifier_byte(bytes[end]) {
                end += 1;
            }
            if end == start {
                return Err(trace_error(
                    use_line,
                    "expected a variable name after '$'",
                    stack,
                ));
            }
            let name = &source[start..end];
            let found = self.lookup_var(name, locals).ok_or_else(|| {
                trace_error(use_line, format!("undefined variable '${}'", name), stack)
            })?;
            if stack.iter().any(|frame| frame.key == found.key) {
                let mut frames: Vec<String> = stack
                    .iter()
                    .map(|frame| format!("${} (line {})", frame.name, frame.line))
                    .collect();
                frames.push(format!("${} (line {})", name, found.line));
                return Err(Error::at(
                    use_line,
                    format!(
                        "circular variable reference '${}' (backtrace: {})",
                        name,
                        frames.join(" -> ")
                    ),
                ));
            }
            stack.push(VarFrame {
                key: found.key.clone(),
                name: name.to_string(),
                line: found.line,
            });
            let expanded =
                self.expand(&found.source, found.line, found.captured.as_ref(), stack)?;
            stack.pop();
            out.push_str(&expanded);
            pos = end;
        }
        Ok(out)
    }

    /// The source text for `name`, expanding a binding if it exists and falling
    /// back to the builtin default otherwise.
    fn source_or_default(
        &self,
        name: &str,
        locals: Option<&Rc<LocalFrame>>,
        fallback_line: usize,
    ) -> Result<(String, usize)> {
        match self.binding_source(name, locals)? {
            Some(found) => Ok(found),
            None => Ok((
                builtin::default_source(name)
                    .expect("every name passed here has a default")
                    .to_string(),
                fallback_line,
            )),
        }
    }

    // --- Typed evaluation ---

    /// Parse `source` as a single scalar (non-sequence) number.
    fn parse_scalar(&self, source: &str, line: usize) -> Result<f64> {
        let expr = expr::parse_expr(source, line)?;
        if !expr.slots().is_empty() {
            return Err(Error::at(
                line,
                "a sequence cannot be used where a scalar value is required",
            ));
        }
        expr::eval(&expr, line, &|_| None)?.ok_or_else(|| {
            Error::at(
                line,
                "a rest cannot be used where a scalar value is required",
            )
        })
    }

    fn eval_number(
        &self,
        name: &str,
        locals: Option<&Rc<LocalFrame>>,
        fallback_line: usize,
    ) -> Result<(f64, usize)> {
        let (source, line) = self.source_or_default(name, locals, fallback_line)?;
        Ok((self.parse_scalar(&source, line)?, line))
    }

    fn eval_integer(
        &self,
        name: &str,
        locals: Option<&Rc<LocalFrame>>,
        fallback_line: usize,
    ) -> Result<(i64, usize)> {
        let (source, line) = self.source_or_default(name, locals, fallback_line)?;
        let value = self.parse_scalar(&source, line)?;
        let integer = exact_int(value).ok_or_else(|| {
            Error::at(
                line,
                format!(
                    "'{}' must be an integer within the exactly representable range",
                    name
                ),
            )
        })?;
        Ok((integer, line))
    }

    fn eval_duration(
        &self,
        name: &str,
        locals: Option<&Rc<LocalFrame>>,
        fallback_line: usize,
    ) -> Result<(f64, Unit, usize)> {
        let (source, line) = self.source_or_default(name, locals, fallback_line)?;
        let (value, unit) = parse_duration(&source, line)?;
        Ok((value, unit, line))
    }

    fn eval_scale(
        &self,
        name: &str,
        locals: Option<&Rc<LocalFrame>>,
        fallback_line: usize,
    ) -> Result<Scale> {
        let (source, line) = self.source_or_default(name, locals, fallback_line)?;
        scale::parse_scale(&source, line)
    }

    fn eval_root(
        &self,
        name: &str,
        locals: Option<&Rc<LocalFrame>>,
        fallback_line: usize,
    ) -> Result<f64> {
        let (source, line) = self.source_or_default(name, locals, fallback_line)?;
        params::parse_root(&source, line)
    }

    /// Resolve `sr`, `ch`, and `bits` from the global scope, validating their
    /// domains. Called at command preparation (for the sample rate) and again
    /// before synthesis, so a declaration-only score is still validated.
    fn output_settings(&self, fallback_line: usize) -> Result<(u32, u16, u16)> {
        let (sample_rate, sample_rate_line) = self.eval_integer("sr", None, fallback_line)?;
        if !(sample_rate > 0 && sample_rate <= u32::MAX as i64) {
            return Err(Error::at(sample_rate_line, "sr must be a positive integer"));
        }
        let (channels, channels_line) = self.eval_integer("ch", None, fallback_line)?;
        if channels != 1 && channels != 2 {
            return Err(Error::at(channels_line, "ch must be 1 or 2"));
        }
        let (bits, bits_line) = self.eval_integer("bits", None, fallback_line)?;
        if bits != 16 {
            return Err(Error::at(bits_line, "only bits=16 is supported"));
        }
        Ok((sample_rate as u32, channels as u16, bits as u16))
    }

    /// Build a command's fresh local scope. Bindings are installed
    /// left-to-right, each capturing the chain visible immediately before it,
    /// so a local override sees the value it shadows and later bindings see
    /// earlier helpers.
    fn command_scope(&self, command: &Command) -> Result<Option<Rc<LocalFrame>>> {
        let mut locals: Option<Rc<LocalFrame>> = None;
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

    /// Evaluate a command into a render plan without producing samples.
    ///
    /// Everything the command needs is resolved here (parameters, slots, scale,
    /// root, mode, tempo, and audio settings), so later state changes cannot
    /// affect it and a discarded command is still fully validated. Builtin
    /// parameters are read through the command's local scope, so local
    /// overrides of `bpm`, `step`, `scale`, `root`, `mode`, `transpose`, `amp`,
    /// and `dur` affect only that command.
    fn prepare_command(&self, command: &Command) -> Result<PreparedCommand> {
        let line = command.line;
        let locals = self.command_scope(command)?;
        let scope = locals.as_ref();

        let (sample_rate, _channels, _bits) = self.output_settings(line)?;

        let (bpm, bpm_line) = self.eval_number("bpm", scope, line)?;
        if !(bpm.is_finite() && bpm > 0.0) {
            return Err(Error::at(bpm_line, "bpm must be a finite positive number"));
        }
        let (step_value, step_unit, step_line) = self.eval_duration("step", scope, line)?;
        if !(step_value.is_finite() && step_value > 0.0) {
            return Err(Error::at(
                step_line,
                "step must be a finite positive duration",
            ));
        }
        let scale = self.eval_scale("scale", scope, line)?;
        let root = self.eval_root("root", scope, line)?;
        let (mode, _mode_line) = self.eval_integer("mode", scope, line)?;

        let pitch_source = self.binding_source("pitch", scope)?;
        let degree_source = self.binding_source("degree", scope)?;
        if pitch_source.is_some() && degree_source.is_some() {
            return Err(Error::at(
                line,
                "'pitch' and 'degree' are mutually exclusive",
            ));
        }
        let pitch = match pitch_source {
            Some((source, source_line)) => Some(params::parse_pitch(&source, source_line)?),
            None => None,
        };
        let degree = match degree_source {
            Some((source, source_line)) => Some(params::parse_step_expr(&source, source_line)?),
            None => None,
        };

        let (transpose_source, transpose_line) =
            self.source_or_default("transpose", scope, line)?;
        let transpose = params::parse_step_expr(&transpose_source, transpose_line)?;
        let (amp_source, amp_line) = self.source_or_default("amp", scope, line)?;
        let amp = expr::parse_expr(&amp_source, amp_line)?;
        let dur_bound = self.binding_source("dur", scope)?.is_some();
        let (dur_source, dur_line) = self.source_or_default("dur", scope, line)?;
        let duration = params::parse_duration_spec(&dur_source, dur_line)?;

        // `dur` uses the reusable duration representation but is initially
        // accepted only by `sine`; other commands report it as unsupported.
        if dur_bound && command.name != "sine" {
            return Err(Error::at(
                line,
                format!(
                    "parameter 'dur' is not supported for command '{}'",
                    command.name
                ),
            ));
        }

        let duration_refs = duration.slots();
        let pitch_refs = match &pitch {
            Some(PitchSpec::Expr { offset, .. }) => offset.slots(),
            _ => Vec::new(),
        };
        let degree_refs = degree.as_ref().map(StepExpr::slots).unwrap_or_default();
        let transpose_refs = transpose.slots();
        let amp_refs = amp.slots();

        let pitch_map = self.resolve_slots(&command.prefix, &pitch_refs, SeqKind::Pitch, line)?;
        let degree_map =
            self.resolve_slots(&command.prefix, &degree_refs, SeqKind::Degree, line)?;
        let transpose_map =
            self.resolve_slots(&command.prefix, &transpose_refs, SeqKind::Transpose, line)?;
        let amp_map = self.resolve_slots(&command.prefix, &amp_refs, SeqKind::Amp, line)?;
        let duration_map =
            self.resolve_slots(&command.prefix, &duration_refs, SeqKind::Duration, line)?;

        let pitch_len = pitch_map.values().map(SlotSeq::len).max().unwrap_or(1);
        let degree_len = degree_map.values().map(SlotSeq::len).max().unwrap_or(1);
        let transpose_len = transpose_map.values().map(SlotSeq::len).max().unwrap_or(1);
        let amp_len = amp_map.values().map(SlotSeq::len).max().unwrap_or(1);
        let duration_len = duration_map.values().map(SlotSeq::len).max().unwrap_or(1);
        let command_len = pitch_len
            .max(degree_len)
            .max(transpose_len)
            .max(amp_len)
            .max(duration_len)
            .max(1);

        // Snapshot the scale, root, and mode for this command; later changes
        // do not affect it.
        let scale_offsets = scale.mode_offsets(mode);

        let step_seconds = match step_unit {
            Unit::Beats => step_value * 60.0 / bpm,
            Unit::Seconds => step_value,
        };
        if !(step_seconds.is_finite() && step_seconds > 0.0) {
            return Err(Error::at(line, "invalid step duration"));
        }
        let samples_per_step = step_seconds * sample_rate as f64;

        let recipe = CommandRecipe {
            line,
            pitch,
            degree,
            transpose,
            amp,
            duration,
            pitch_map,
            degree_map,
            transpose_map,
            amp_map,
            duration_map,
            root,
            scale_offsets,
            step_seconds,
            samples_per_step,
        };
        let values = recipe.materialize(command_len)?;
        Ok(PreparedCommand { recipe, values })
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
            if !crate::util::is_identifier(&full) {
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

    /// Synthesize one prepared pattern into its own buffer at pattern time zero.
    ///
    /// The buffer is exactly the pattern's longest command length; shorter
    /// commands have been cycled to fill it and are clipped at its end.
    fn synthesize_pattern(&self, pattern: &Pattern) -> Vec<f64> {
        let mut buffer = vec![0.0; pattern.rendered_len];
        for command in &pattern.commands {
            synthesize_command(&command.values, &mut buffer, self.sample_rate as f64);
        }
        buffer
    }

    fn finish(mut self) -> Result<Render> {
        // Resolve the output configuration before synthesis, which also
        // validates a declaration-only score that never prepares a command.
        let (sample_rate, channels, _bits) = self.output_settings(1)?;
        self.sample_rate = sample_rate;
        self.channels = channels;

        // A file may end without a trailing separator; commit the last pattern.
        self.commit_pattern()?;

        // Place the selected patterns on a fresh logical timeline. Only the
        // retained patterns are synthesized, so discarded audio costs nothing
        // and the selected audio always starts at time zero.
        let mut mix: Vec<f64> = Vec::new();
        let mut score_time = 0.0f64;
        for pattern in &self.patterns {
            let buffer = self.synthesize_pattern(pattern);
            if !buffer.is_empty() {
                let start = (score_time * self.sample_rate as f64).round();
                if start.is_finite() && start >= 0.0 {
                    let start = start as usize;
                    let end = start.saturating_add(buffer.len());
                    if mix.len() < end {
                        mix.resize(end, 0.0);
                    }
                    for (offset, sample) in buffer.iter().enumerate() {
                        mix[start + offset] += *sample;
                    }
                }
            }
            score_time += pattern.logical_duration;
        }

        for (index, sample) in mix.iter().enumerate() {
            if !sample.is_finite() || *sample < -1.0 || *sample > 1.0 {
                return Err(Error::new(format!(
                    "mix sample {} is out of range ({})",
                    index, sample
                )));
            }
        }
        Ok(Render {
            samples: mix,
            sample_rate: self.sample_rate,
            channels: self.channels,
        })
    }
}

/// Attach an evaluation backtrace to an expansion error.
fn trace_error(line: usize, message: impl Into<String>, stack: &[VarFrame]) -> Error {
    let mut message = message.into();
    if !stack.is_empty() {
        let frames: Vec<String> = stack
            .iter()
            .map(|frame| format!("${} (line {})", frame.name, frame.line))
            .collect();
        message.push_str(&format!(" (expanded through {})", frames.join(" -> ")));
    }
    Error::at(line, message)
}

/// Add one command's samples into `buffer` starting at offset zero.
///
/// Note ends beyond `buffer` are clipped by the iterator bound, so a command
/// cycled past the pattern end simply stops at the pattern boundary.
fn synthesize_command(command: &CommandValues, buffer: &mut [f64], sample_rate: f64) {
    let mut phase = 0.0f64;
    let mut last_freq: Option<f64> = None;

    for step in 0..command.pitch_steps.len() {
        let start = command.boundaries[step];
        let end = command.boundaries[step + 1];
        match command.pitch_steps[step] {
            None => {
                for _ in start..end {
                    if let Some(freq) = last_freq {
                        phase += freq / sample_rate;
                    }
                }
            }
            Some(midi) => {
                let freq = params::midi_to_freq(midi.clamp(0.0, 127.0));
                last_freq = Some(freq);
                let gain = command.amp_steps[step];
                for sample in buffer.iter_mut().take(end).skip(start) {
                    *sample += (std::f64::consts::TAU * phase).sin() * gain;
                    phase += freq / sample_rate;
                }
            }
        }
    }
}

/// Convert a logical sample position to a `usize` sample index.
///
/// The position must be finite, non-negative, and small enough to represent.
/// Values that are not are reported rather than silently saturating, so an
/// overflowing score fails compilation instead of producing a wrong render.
fn to_sample_index(value: f64, line: usize) -> Result<usize> {
    if !value.is_finite() || value < 0.0 {
        return Err(Error::at(
            line,
            "command duration is not a finite non-negative time",
        ));
    }
    let rounded = value.round();
    if rounded >= usize::MAX as f64 {
        return Err(Error::at(line, "command duration is too long to render"));
    }
    Ok(rounded as usize)
}

fn parse_number(value: &str, line: usize) -> Result<f64> {
    let expr = expr::parse_expr(value, line)?;
    if !expr.slots().is_empty() {
        return Err(Error::at(
            line,
            "a sequence cannot be used where a scalar number is required",
        ));
    }
    expr::eval(&expr, line, &|_| None)?.ok_or_else(|| Error::at(line, "invalid numeric expression"))
}

fn parse_duration(value: &str, line: usize) -> Result<(f64, Unit)> {
    if let Some(number) = value.strip_suffix('b') {
        Ok((parse_number(number, line)?, Unit::Beats))
    } else if let Some(number) = value.strip_suffix('s') {
        Ok((parse_number(number, line)?, Unit::Seconds))
    } else {
        Err(Error::at(
            line,
            "duration must end with 'b' (beats) or 's' (seconds)",
        ))
    }
}

/// Parse and render a complete source file.
pub fn render(source: &str) -> Result<Render> {
    let items = score::parse(source)?;
    let mut evaluator = Evaluator::new();
    for item in &items {
        evaluator.exec_item(item)?;
    }
    evaluator.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render_ok(source: &str) -> Render {
        render(source).unwrap()
    }

    #[test]
    fn example_renders_four_seconds_of_stereo() {
        let render = render_ok("bpm=120 step=1b\n\n0: 01234567\n: sine pitch=C4+&0\n");
        assert_eq!(render.sample_rate, 48000);
        assert_eq!(render.channels, 2);
        // 8 steps of 0.5s at 48 kHz.
        assert_eq!(render.samples.len(), 192_000);
        // First sample is sin(0) = 0.
        assert_eq!(render.samples[0], 0.0);
    }

    #[test]
    fn slot_free_command_is_one_step() {
        let render = render_ok("bpm=120 step=1b\n: sine\n");
        // 1 step of 0.5s at 48 kHz.
        assert_eq!(render.samples.len(), 24_000);
    }

    #[test]
    fn later_bpm_changes_affect_later_patterns() {
        let render = render_ok("step=1b bpm=60\n: sine amp=0.25\n\nbpm=120\n: sine amp=0.25\n");
        // First pattern: 1 second (48 000 samples). Second pattern begins at
        // sample 48 000 and lasts 0.5 second, so the mix is 72 000 samples.
        assert_eq!(render.samples.len(), 72_000);
    }

    #[test]
    fn amp_sequence_scales() {
        let render = render_ok("bpm=120 step=1b sr=8\n0: z0\n: sine amp=&0\n");
        // 2 steps of 0.5s at 8 Hz = 8 samples.
        assert_eq!(render.samples.len(), 8);
    }

    #[test]
    fn undefined_slot_is_an_error() {
        let err = render(": sine pitch=C4+&0\n").unwrap_err();
        assert_eq!(err.line, Some(1));
    }

    #[test]
    fn uppercase_names_are_allowed_but_slot_values_stay_base36() {
        // Uppercase and underscore slot names are ordinary identifiers now,
        // and a slot value may be referenced through one.
        assert!(render("A_1: 0123\n: sine pitch=C4+&A_1\n").is_ok());
        // Slot values remain lowercase base-36 sequence characters.
        assert!(render("0: A\n: sine pitch=C4+&0\n").is_err());
        // An undefined uppercase slot is still an undefined slot.
        assert!(render("0: 1\n: sine pitch=C4+&A\n").is_err());
        // A glued prefix is not accepted.
        assert!(render("0: 1\n:0sine pitch=C4+&0\n").is_err());
    }

    #[test]
    fn out_of_range_mix_is_rejected() {
        let err = render("bpm=120 step=1b\n: sine amp=2\n").unwrap_err();
        assert!(err.message.contains("out of range"));
    }

    #[test]
    fn settings_after_music_are_rejected() {
        let err = render(": sine\nsr=8000\n").unwrap_err();
        assert_eq!(err.line, Some(2));
    }

    #[test]
    fn duplicate_output_settings_are_rejected() {
        assert!(render("sr=8000 sr=8000\n: sine\n").is_err());
        assert!(render("ch=1 ch=2\n: sine\n").is_err());
        assert!(render("bits=16 bits=16\n: sine\n").is_err());
    }

    #[test]
    fn prefix_resolution() {
        let render = render_ok("bpm=120 step=1b sr=8\n123c: 00\n:123 sine pitch=C4+&c\n");
        assert_eq!(render.samples.len(), 8);
    }

    #[test]
    fn rest_before_first_pitch_stays_at_zero_phase() {
        let render = render_ok("bpm=120 step=1b sr=4\n0: .0\n: sine pitch=C4+&0\n");
        // Step 0 is a rest: silence. Step 1 starts from phase 0, so first
        // sample of step 1 is sin(0) = 0.
        assert_eq!(render.samples.len(), 4);
        assert_eq!(render.samples[0], 0.0);
        assert_eq!(render.samples[2], 0.0);
    }

    #[test]
    fn mono_is_selected_by_channel_setting() {
        let render = render_ok("ch=1\n: sine\n");
        assert_eq!(render.channels, 1);
    }

    #[test]
    fn constant_rest_is_silent() {
        let render = render_ok("bpm=120 step=1b sr=8\n: sine pitch=.\n");
        assert_eq!(render.samples.len(), 4);
        assert!(render.samples.iter().all(|&s| s == 0.0));
    }

    #[test]
    fn longest_sequence_sets_length() {
        let render =
            render_ok("bpm=120 step=1b sr=8\n0: 01234567\n1: z0\n: sine pitch=C4+&0 amp=&1\n");
        // Pitch is 8 steps, amp 2; the command is 8 steps of 4 samples.
        assert_eq!(render.samples.len(), 32);
    }

    #[test]
    fn amp_expression_is_evaluated_per_step() {
        let render = render_ok("bpm=120 step=1b sr=8\n0: z0\n: sine amp=&0/2\n");
        assert_eq!(render.samples.len(), 8);
        // Step 0 has amp 0.5, step 1 has amp 0.0.
        assert!(render.samples[4..8].iter().all(|&s| s == 0.0));
    }

    #[test]
    fn accidentals_and_midi_bases_agree() {
        let sharp = render_ok("bpm=120 step=1b sr=8\n: sine pitch=C#4 amp=0.5\n");
        let flat = render_ok("bpm=120 step=1b sr=8\n: sine pitch=Db4 amp=0.5\n");
        let midi = render_ok("bpm=120 step=1b sr=8\n: sine pitch=61 amp=0.5\n");
        assert_eq!(sharp.samples, flat.samples);
        assert_eq!(sharp.samples, midi.samples);
    }

    #[test]
    fn boundaries_are_rounded_absolutely() {
        // 0.5 s at 3 Hz is 1.5 samples per step; two steps round to 3 samples.
        let render = render_ok("bpm=120 step=1b sr=3\n0: 00\n: sine pitch=C4+&0 amp=0.5\n");
        assert_eq!(render.samples.len(), 3);
    }

    #[test]
    fn invalid_settings_are_rejected() {
        assert!(render("bpm=0\n: sine\n").is_err());
        assert!(render("bpm=-1\n: sine\n").is_err());
        assert!(render("step=0b\n: sine\n").is_err());
        assert!(render("step=1\n: sine\n").is_err());
        assert!(render("sr=0\n: sine\n").is_err());
        assert!(render("ch=3\n: sine\n").is_err());
        assert!(render("bits=8\n: sine\n").is_err());
        // Arbitrary global names are string-valued helpers, not settings.
        assert!(render("unknown=1\n: sine\n").is_ok());
    }

    #[test]
    fn seconds_step_is_independent_of_bpm() {
        let a = render_ok("bpm=60 step=1s sr=8\n: sine amp=0.5\n");
        let b = render_ok("bpm=240 step=1s sr=8\n: sine amp=0.5\n");
        assert_eq!(a.samples.len(), 8);
        assert_eq!(b.samples.len(), 8);
    }

    /// Render a single-step command and compare it to an equivalent pitch.
    fn assert_degree_equals_pitch(settings: &str, params: &str, pitch: &str) {
        let by_degree = render_ok(&format!(
            "bpm=120 step=1b sr=8\n{}\n: sine {} amp=0.5\n",
            settings, params
        ));
        let by_pitch = render_ok(&format!(
            "bpm=120 step=1b sr=8\n: sine pitch={} amp=0.5\n",
            pitch
        ));
        assert_eq!(by_degree.samples, by_pitch.samples);
        assert_eq!(by_degree.samples.len(), 4);
    }

    #[test]
    fn defaults_are_major_c4_mode_zero() {
        assert_degree_equals_pitch("", "degree=0", "C4");
        assert_degree_equals_pitch("", "degree=4", "G4");
        assert_degree_equals_pitch("", "degree=7", "C5");
        assert_degree_equals_pitch("", "degree=-1", "B3");
        assert_degree_equals_pitch("", "degree=-7", "C3");
    }

    #[test]
    fn named_and_custom_scales_map_degrees() {
        assert_degree_equals_pitch("scale=minor", "degree=2", "D#4");
        assert_degree_equals_pitch("scale=harmonic-minor", "degree=6", "B4");
        assert_degree_equals_pitch("scale=whole-tone", "degree=3", "F#4");
        assert_degree_equals_pitch("scale=02479", "degree=3", "G4");
        // A one-note scale still advances in octaves.
        assert_degree_equals_pitch("scale=0", "degree=5", "C9");
    }

    #[test]
    fn root_setting_selects_the_tonic() {
        assert_degree_equals_pitch("root=G3", "degree=0", "G3");
        assert_degree_equals_pitch("root=60", "degree=4", "G4");
        assert_degree_equals_pitch("root=C-4", "degree=0", "C4");
    }

    #[test]
    fn mode_affects_degrees_but_not_explicit_pitch() {
        // Dorian degree 6 is A#4 rather than the Ionian B4.
        assert_degree_equals_pitch("mode=1", "degree=6", "A#4");
        // Explicit pitch ignores the mode.
        let mode_two = render_ok("bpm=120 step=1b sr=8\nmode=2\n: sine pitch=C4 amp=0.5\n");
        let mode_zero = render_ok("bpm=120 step=1b sr=8\n: sine pitch=C4 amp=0.5\n");
        assert_eq!(mode_two.samples, mode_zero.samples);
    }

    #[test]
    fn mode_wraps_and_negatives_match() {
        let wrapped = render_ok("bpm=120 step=1b sr=8\nmode=8\n: sine degree=6 amp=0.5\n");
        let explicit = render_ok("bpm=120 step=1b sr=8\nmode=1\n: sine degree=6 amp=0.5\n");
        assert_eq!(wrapped.samples, explicit.samples);

        let negative = render_ok("bpm=120 step=1b sr=8\nmode=-1\n: sine degree=6 amp=0.5\n");
        let positive = render_ok("bpm=120 step=1b sr=8\nmode=6\n: sine degree=6 amp=0.5\n");
        assert_eq!(negative.samples, positive.samples);
    }

    #[test]
    fn scale_settings_affect_only_later_commands() {
        // A scale change in a later pattern leaves the earlier pattern
        // untouched.
        let before =
            render_ok("bpm=120 step=1b sr=8\nscale=major\n0: 6\n: sine degree=&0 amp=0.5\n");
        let after =
            render_ok("bpm=120 step=1b sr=8\n0: 6\n: sine degree=&0 amp=0.5\n\nscale=minor\n");
        assert_eq!(before.samples, after.samples);
        // But it does change a later command.
        let minor =
            render_ok("bpm=120 step=1b sr=8\nscale=minor\n1: 2\n: sine degree=&1 amp=0.5\n");
        let major = render_ok("bpm=120 step=1b sr=8\n1: 2\n: sine degree=&1 amp=0.5\n");
        assert_ne!(minor.samples, major.samples);
    }

    #[test]
    fn scale_root_and_mode_are_mutable_between_patterns() {
        assert!(render(
            "bpm=120 step=1b sr=8\n: sine amp=0.5\n\nscale=minor root=D4 mode=1\n: sine degree=0 amp=0.5\n"
        )
        .is_ok());
    }

    #[test]
    fn degree_expressions_and_prefix_slot_references() {
        let render = render_ok("bpm=120 step=1b sr=8\n123c: 00\n:123 sine degree=&c amp=0.5\n");
        assert_eq!(render.samples.len(), 8);
        // Expressions are evaluated per step; degree `0+0` is the root.
        assert_degree_equals_pitch("", "degree=0+0", "C4");
    }

    #[test]
    fn degree_rests_are_silent_and_propagate() {
        let direct = render_ok("bpm=120 step=1b sr=8\n: sine degree=. amp=0.5\n");
        assert!(direct.samples.iter().all(|&s| s == 0.0));
        let via_slot = render_ok("bpm=120 step=1b sr=8\n0: .\n: sine degree=&0+1 amp=0.5\n");
        assert!(via_slot.samples.iter().all(|&s| s == 0.0));
    }

    #[test]
    fn degree_must_be_an_exact_integer() {
        assert!(render(": sine degree=1.5\n").is_err());
        assert!(render(": sine degree=9007199254740992\n").is_err());
        assert!(render(": sine degree=0/0\n").is_err());
        assert!(render(": sine degree=9007199254740991\n").is_ok());
        assert!(render(": sine degree=-9007199254740991\n").is_ok());
    }

    #[test]
    fn mode_must_be_an_exact_integer() {
        assert!(render("mode=1.5\n: sine\n").is_err());
        assert!(render("mode=9007199254740992\n: sine\n").is_err());
        assert!(render("mode=1+1\n: sine\n").is_ok());
        assert!(render("mode=-3\n: sine\n").is_ok());
    }

    #[test]
    fn pitch_and_degree_are_mutually_exclusive() {
        let err = render(": sine pitch=C4 degree=0\n").unwrap_err();
        assert!(err.message.contains("mutually exclusive"));
        assert!(render(": sine degree=0 pitch=C4\n").is_err());
    }

    #[test]
    fn implicit_a4_and_transpose() {
        let implicit = render_ok("bpm=120 step=1b sr=8\n: sine transpose=12 amp=0.5\n");
        let explicit = render_ok("bpm=120 step=1b sr=8\n: sine pitch=A5 amp=0.5\n");
        assert_eq!(implicit.samples, explicit.samples);
    }

    #[test]
    fn transpose_combines_with_pitch_and_degree() {
        assert_degree_equals_pitch("", "degree=0 transpose=1", "C#4");
        let by_transpose = render_ok("bpm=120 step=1b sr=8\n: sine pitch=C4 transpose=2 amp=0.5\n");
        let by_pitch = render_ok("bpm=120 step=1b sr=8\n: sine pitch=D4 amp=0.5\n");
        assert_eq!(by_transpose.samples, by_pitch.samples);
    }

    #[test]
    fn fractional_transpose_is_added() {
        let fractional = render_ok("bpm=120 step=1b sr=8\n: sine pitch=C4 transpose=0.5 amp=0.5\n");
        let equivalent = render_ok("bpm=120 step=1b sr=8\n: sine pitch=60+0.5 amp=0.5\n");
        assert_eq!(fractional.samples, equivalent.samples);
    }

    #[test]
    fn transpose_rest_propagates() {
        let via_slot =
            render_ok("bpm=120 step=1b sr=8\n0: .\n: sine pitch=C4 transpose=&0 amp=0.5\n");
        assert!(via_slot.samples.iter().all(|&s| s == 0.0));
        let direct = render_ok("bpm=120 step=1b sr=8\n: sine transpose=. amp=0.5\n");
        assert!(direct.samples.iter().all(|&s| s == 0.0));
    }

    #[test]
    fn transpose_sequence_participates_in_command_length() {
        // The transpose sequence is two steps long, so the command is two
        // steps (8 samples at 8 Hz, 0.5 s per step).
        let render =
            render_ok("bpm=120 step=1b sr=8\n1: 12\n: sine pitch=C4 transpose=&1 amp=0.5\n");
        assert_eq!(render.samples.len(), 8);
    }

    #[test]
    fn computed_midi_is_clamped_to_the_midi_range() {
        let low = render_ok("bpm=120 step=1b sr=8\n: sine pitch=-1000 amp=0.5\n");
        let zero = render_ok("bpm=120 step=1b sr=8\n: sine pitch=0 amp=0.5\n");
        assert_eq!(low.samples, zero.samples);

        let high = render_ok("bpm=120 step=1b sr=8\n: sine pitch=C4 transpose=1000 amp=0.5\n");
        let top = render_ok("bpm=120 step=1b sr=8\n: sine pitch=127 amp=0.5\n");
        assert_eq!(high.samples, top.samples);

        // The root is not independently clamped before transposition.
        let high_root =
            render_ok("bpm=120 step=1b sr=8\nroot=200\n: sine degree=0 transpose=-140 amp=0.5\n");
        let c4 = render_ok("bpm=120 step=1b sr=8\n: sine pitch=C4 amp=0.5\n");
        assert_eq!(high_root.samples, c4.samples);
    }

    #[test]
    fn duplicate_parameters_are_rejected_but_helpers_are_allowed() {
        assert!(render(": sine pitch=C4 pitch=C4\n").is_err());
        assert!(render(": sine degree=0 degree=0\n").is_err());
        assert!(render(": sine transpose=0 transpose=0\n").is_err());
        assert!(render(": sine amp=1 amp=1\n").is_err());
        assert!(render(": sine helper=1 helper=2\n").is_err());
        // Arbitrary helper bindings are accepted and simply go unused.
        assert!(render(": sine helper=1\n").is_ok());
        assert!(render(": sine helper=&missing\n").is_ok());
    }

    #[test]
    fn invalid_scale_and_root_settings_are_rejected() {
        assert!(render("scale=bogus\n: sine\n").is_err());
        assert!(render("scale=1\n: sine\n").is_err());
        assert!(render("scale=0z\n: sine\n").is_err());
        assert!(render("root=H4\n: sine\n").is_err());
        assert!(render("root=C\n: sine\n").is_err());
        assert!(render("root=C4+1\n: sine\n").is_err());
    }

    #[test]
    fn commands_in_one_pattern_are_concurrent() {
        // Two simultaneous lines sum into the same pattern buffer at local
        // time zero, so they equal one line at double the amplitude.
        let concurrent =
            render_ok("bpm=120 step=1b sr=8\n: sine pitch=C4 amp=0.25\n: sine pitch=C4 amp=0.25\n");
        let doubled = render_ok("bpm=120 step=1b sr=8\n: sine pitch=C4 amp=0.5\n");
        assert_eq!(concurrent.samples, doubled.samples);
        assert_eq!(concurrent.samples.len(), 4);
    }

    #[test]
    fn sequential_patterns_are_concatenated() {
        let sequenced =
            render_ok("bpm=120 step=1b sr=8\n: sine pitch=C4 amp=0.5\n\n: sine pitch=G4 amp=0.5\n");
        // Two one-step patterns, not one four-sample mix.
        assert_eq!(sequenced.samples.len(), 8);

        let first = render_ok("bpm=120 step=1b sr=8\n: sine pitch=C4 amp=0.5\n");
        let second = render_ok("bpm=120 step=1b sr=8\n: sine pitch=G4 amp=0.5\n");
        assert_eq!(&sequenced.samples[..4], &first.samples[..]);
        assert_eq!(&sequenced.samples[4..], &second.samples[..]);
    }

    #[test]
    fn pattern_start_uses_cumulative_logical_time() {
        // At 3 Hz one 0.5 s step is 1.5 samples. Starts are round(0) = 0,
        // round(1.5) = 2, round(3.0) = 3, and each pattern renders two samples,
        // so the mix is five samples, not round(1.5) * 3 = 6.
        let render = render_ok(
            "bpm=120 step=1b sr=3\n: sine amp=0.25\n\n: sine amp=0.25\n\n: sine amp=0.25\n",
        );
        assert_eq!(render.samples.len(), 5);
    }

    #[test]
    fn pattern_duration_is_the_maximum_command_duration() {
        // The first pattern has a four-step command and a two-step command; its
        // duration is four steps (16 samples at 8 Hz), not the sum of six. The
        // following one-step pattern therefore starts at sample 16.
        let render = render_ok(
            "bpm=120 step=1b sr=8\n0: 0123\n1: 01\n: sine pitch=C4+&0 amp=0.2\n: sine pitch=C4+&1 amp=0.2\n\n: sine pitch=C4 amp=0.1\n",
        );
        assert_eq!(render.samples.len(), 20);
    }

    #[test]
    fn slot_definitions_persist_across_patterns() {
        let render = render_ok(
            "bpm=120 step=1b sr=8\n0: 1\n: sine pitch=C4+&0 amp=0.5\n\n0: 2\n: sine pitch=C4+&0 amp=0.5\n",
        );
        assert_eq!(render.samples.len(), 8);
        // A redefinition affects only the later pattern.
        let first = render_ok("bpm=120 step=1b sr=8\n0: 1\n: sine pitch=C4+&0 amp=0.5\n");
        let second = render_ok("bpm=120 step=1b sr=8\n0: 2\n: sine pitch=C4+&0 amp=0.5\n");
        assert_eq!(&render.samples[..4], &first.samples[..]);
        assert_eq!(&render.samples[4..], &second.samples[..]);
    }

    #[test]
    fn settings_between_patterns_affect_later_audio() {
        let with_setting = render_ok(
            "bpm=120 step=1b sr=8\n: sine pitch=C4 amp=0.5\n\nroot=D4\n: sine degree=0 amp=0.5\n",
        );
        let explicit =
            render_ok("bpm=120 step=1b sr=8\n: sine pitch=C4 amp=0.5\n\n: sine pitch=D4 amp=0.5\n");
        assert_eq!(with_setting.samples, explicit.samples);
    }

    #[test]
    fn global_declarations_inside_a_pattern_are_rejected() {
        let err = render("bpm=120 step=1b sr=8\n: sine amp=0.5\nbpm=60\n").unwrap_err();
        assert_eq!(err.line, Some(3));
        assert!(err.message.contains("blank line"));

        let err = render(": sine amp=0.5\n0: 1\n").unwrap_err();
        assert_eq!(err.line, Some(2));
        assert!(err.message.contains("blank line"));

        // A separator commits the pattern and makes the declaration legal.
        assert!(render(": sine amp=0.5\n\nbpm=60\n: sine amp=0.5\n").is_ok());
    }

    #[test]
    fn leading_trailing_and_consecutive_blanks_add_no_time() {
        let padded = render_ok("\n\nbpm=120 step=1b sr=8\n\n: sine amp=0.5\n\n\n");
        let plain = render_ok("bpm=120 step=1b sr=8\n: sine amp=0.5\n");
        assert_eq!(padded.samples, plain.samples);
        assert_eq!(padded.samples.len(), 4);

        let one = render_ok("bpm=120 step=1b sr=8\n: sine amp=0.5\n\n: sine amp=0.5\n");
        let many = render_ok("bpm=120 step=1b sr=8\n: sine amp=0.5\n\n\n\n: sine amp=0.5\n");
        assert_eq!(one.samples, many.samples);
    }

    #[test]
    fn range_validation_runs_after_pattern_placement() {
        // Two concurrent 0.7 lines exceed the legal range within one pattern.
        let err = render(
            "bpm=120 step=1b sr=8\n: sine pitch=C4 amp=0.7\n: sine pitch=C4 amp=0.7\n\n: sine amp=0.1\n",
        )
        .unwrap_err();
        assert!(err.message.contains("out of range"));
    }

    #[test]
    fn empty_and_global_only_scores_are_empty() {
        let empty = render_ok("");
        assert!(empty.samples.is_empty());
        assert_eq!(empty.sample_rate, 48_000);
        assert_eq!(empty.channels, 2);

        let globals = render_ok("sr=8000 ch=1 scale=minor root=G3 mode=2\n");
        assert!(globals.samples.is_empty());
        assert_eq!(globals.sample_rate, 8000);
        assert_eq!(globals.channels, 1);
    }

    #[test]
    fn top_level_output_settings_stay_top_level() {
        // Even after a separator, a single-declaration output setting cannot
        // follow the first slot or command.
        assert!(render(": sine\n\nsr=8000\n").is_err());
        assert!(render("0: 1\nsr=8000\n: sine\n").is_err());
        assert!(render("sr=8000\n: sine\n").is_ok());
    }

    /// Render a selection score and compare it to the marker-free score that
    /// describes only the selected interval.
    fn assert_selection(source: &str, expected: &str) {
        let selected = render(source).unwrap();
        let plain = render(expected).unwrap();
        assert_eq!(selected.samples, plain.samples);
        assert_eq!(selected.sample_rate, plain.sample_rate);
        assert_eq!(selected.channels, plain.channels);
    }

    #[test]
    fn pre_selection_audio_is_discarded() {
        assert_selection(
            "bpm=120 step=1b sr=8\n: sine pitch=C4 amp=0.5\n\n: sine pitch=D4 amp=0.5\n/\n: sine pitch=E4 amp=0.5\n",
            "bpm=120 step=1b sr=8\n: sine pitch=E4 amp=0.5\n",
        );
    }

    #[test]
    fn marker_commits_an_open_pattern() {
        // No blank line before `/`: the marker still commits the C4 pattern, so
        // C4 and E4 are not mixed into one pattern.
        assert_selection(
            "bpm=120 step=1b sr=8\n: sine pitch=C4 amp=0.5\n/\n: sine pitch=E4 amp=0.5\n",
            "bpm=120 step=1b sr=8\n: sine pitch=E4 amp=0.5\n",
        );
    }

    #[test]
    fn comment_lines_do_not_commit_before_a_marker() {
        // The comment is ignored, so the C4 pattern is still open when `/`
        // commits it and the selection is only E4.
        assert_selection(
            "bpm=120 step=1b sr=8\n: sine pitch=C4 amp=0.5\n# comment\n/\n: sine pitch=E4 amp=0.5\n",
            "bpm=120 step=1b sr=8\n: sine pitch=E4 amp=0.5\n",
        );
    }

    #[test]
    fn blank_lines_around_markers_add_no_time() {
        assert_selection(
            "bpm=120 step=1b sr=8\n\n/\n\n: sine pitch=E4 amp=0.5\n\n",
            "bpm=120 step=1b sr=8\n: sine pitch=E4 amp=0.5\n",
        );
    }

    #[test]
    fn repeated_start_markers_move_the_goalpost() {
        // Two patterns are collected after the first `/` and then discarded by
        // the second, which must also reset the rendered timeline.
        assert_selection(
            "bpm=120 step=1b sr=8\n/\n: sine pitch=C4 amp=0.5\n\n: sine pitch=D4 amp=0.5\n/\n: sine pitch=E4 amp=0.5\n",
            "bpm=120 step=1b sr=8\n: sine pitch=E4 amp=0.5\n",
        );
    }

    #[test]
    fn lone_end_marker_selects_the_prefix() {
        assert_selection(
            "bpm=120 step=1b sr=8\n: sine pitch=C4 amp=0.5\n.\n: sine pitch=E4 amp=0.5\n",
            "bpm=120 step=1b sr=8\n: sine pitch=C4 amp=0.5\n",
        );
    }

    #[test]
    fn lone_start_marker_selects_the_suffix() {
        assert_selection(
            "bpm=120 step=1b sr=8\n: sine pitch=C4 amp=0.5\n/\n: sine pitch=E4 amp=0.5\n",
            "bpm=120 step=1b sr=8\n: sine pitch=E4 amp=0.5\n",
        );
    }

    #[test]
    fn selected_audio_starts_at_time_zero() {
        // Discarded pattern duration must not leave leading silence after `/`.
        assert_selection(
            "bpm=120 step=1b sr=8\n: sine pitch=C4 amp=0.5\n\n: sine pitch=D4 amp=0.5\n\n: sine pitch=E4 amp=0.5\n/\n: sine pitch=G4 amp=0.5\n",
            "bpm=120 step=1b sr=8\n: sine pitch=G4 amp=0.5\n",
        );
    }

    #[test]
    fn selected_commands_in_one_pattern_are_concurrent() {
        assert_selection(
            "bpm=120 step=1b sr=8\n/\n: sine pitch=C4 amp=0.25\n: sine pitch=C4 amp=0.25\n",
            "bpm=120 step=1b sr=8\n: sine pitch=C4 amp=0.25\n: sine pitch=C4 amp=0.25\n",
        );
    }

    #[test]
    fn selected_patterns_keep_sequential_placement() {
        assert_selection(
            "bpm=120 step=1b sr=8\n: sine pitch=C4 amp=0.5\n/\n: sine pitch=C4 amp=0.5\n\n: sine pitch=G4 amp=0.5\n",
            "bpm=120 step=1b sr=8\n: sine pitch=C4 amp=0.5\n\n: sine pitch=G4 amp=0.5\n",
        );
    }

    #[test]
    fn end_marker_commits_and_retains_the_open_pattern() {
        assert_selection(
            "bpm=120 step=1b sr=8\n: sine pitch=C4 amp=0.5\n/\n: sine pitch=E4 amp=0.5\n.\n: sine pitch=G4 amp=0.5\n",
            "bpm=120 step=1b sr=8\n: sine pitch=E4 amp=0.5\n",
        );
    }

    #[test]
    fn empty_selection_renders_empty() {
        let render = render("bpm=120 step=1b sr=8\n: sine pitch=C4 amp=0.5\n/\n.\n").unwrap();
        assert!(render.samples.is_empty());
        assert_eq!(render.sample_rate, 8);
        assert_eq!(render.channels, 2);
    }

    #[test]
    fn declaration_only_selection_renders_empty() {
        let render = render("bpm=120 step=1b sr=8\n/\nscale=minor\n").unwrap();
        assert!(render.samples.is_empty());
        assert_eq!(render.sample_rate, 8);
    }

    #[test]
    fn pre_selection_state_is_kept_for_the_selection() {
        // A root and a slot defined before `/` still shape selected commands.
        assert_selection(
            "bpm=120 step=1b sr=8\nroot=D4\n0: 1\n/\n: sine degree=&0 amp=0.5\n",
            "bpm=120 step=1b sr=8\nroot=D4\n0: 1\n: sine degree=&0 amp=0.5\n",
        );
    }

    #[test]
    fn selected_declarations_apply_to_later_selected_patterns() {
        assert_selection(
            "bpm=120 step=1b sr=8\n/\n: sine pitch=C4 amp=0.5\n\nroot=D4\n: sine degree=0 amp=0.5\n",
            "bpm=120 step=1b sr=8\n: sine pitch=C4 amp=0.5\n\nroot=D4\n: sine degree=0 amp=0.5\n",
        );
    }

    #[test]
    fn source_after_the_end_marker_is_not_validated() {
        let render = render("bpm=120 step=1b sr=8\n: sine amp=0.5\n.\nthis is not valid !!!\n");
        assert!(render.is_ok());
    }

    #[test]
    fn errors_before_the_selection_still_fail() {
        let err = render("bpm=120 step=1b sr=8\n: sine pitch=C4+&missing\n/\n: sine amp=0.5\n")
            .unwrap_err();
        assert_eq!(err.line, Some(2));
    }

    #[test]
    fn errors_inside_the_selection_still_fail() {
        let err = render("bpm=120 step=1b sr=8\n/\n: sine pitch=C4+&missing\n").unwrap_err();
        assert_eq!(err.line, Some(3));
    }

    #[test]
    fn mix_range_is_validated_for_the_selection() {
        let err = render("bpm=120 step=1b\n/\n: sine amp=2\n").unwrap_err();
        assert!(err.message.contains("out of range"));
    }

    // --- Variable note durations (`dur`) ---

    #[test]
    fn dur_defaults_to_one_step_per_note() {
        let plain = render_ok("bpm=120 step=1b sr=8\n: sine pitch=C4 amp=0.5\n");
        let explicit = render_ok("bpm=120 step=1b sr=8\n: sine pitch=C4 dur=1 amp=0.5\n");
        assert_eq!(plain.samples, explicit.samples);
        assert_eq!(plain.samples.len(), 4);

        let plain = render_ok("bpm=120 step=1b sr=8\n0: 0123\n: sine pitch=C4+&0 amp=0.5\n");
        let explicit =
            render_ok("bpm=120 step=1b sr=8\n0: 0123\n: sine pitch=C4+&0 dur=1 amp=0.5\n");
        assert_eq!(plain.samples, explicit.samples);
        assert_eq!(plain.samples.len(), 16);
    }

    #[test]
    fn constant_and_rational_durations() {
        // One note of two steps at 8 Hz is 8 samples.
        let render = render_ok("bpm=120 step=1b sr=8\n: sine dur=2 amp=0.5\n");
        assert_eq!(render.samples.len(), 8);

        // 0.5 s * 512 Hz = 256 samples per step; 1/16 of a step is 16 samples.
        let render = render_ok("bpm=120 step=1b sr=512\n: sine dur=1/16 amp=0.5\n");
        assert_eq!(render.samples.len(), 16);
    }

    #[test]
    fn base36_duration_slots_and_arithmetic() {
        // 1/16 + 2/16 + 3/16 = 6/16 of a step = 96 samples at 256/step.
        let render = render_ok("bpm=120 step=1b sr=512\n0: 123\n: sine dur=&0/16 amp=0.5\n");
        assert_eq!(render.samples.len(), 96);

        // `a` is the base-36 value 10: 10/16 of a step = 160 samples.
        let render = render_ok("bpm=120 step=1b sr=512\n0: a\n: sine dur=&0/16 amp=0.5\n");
        assert_eq!(render.samples.len(), 160);
    }

    #[test]
    fn duration_slots_resolve_through_the_command_prefix() {
        // `&c` on a `123`-prefixed command reads slot `123c`.
        let render = render_ok("bpm=120 step=1b sr=512\n123c: 11\n:123 sine dur=&c/16 amp=0.5\n");
        assert_eq!(render.samples.len(), 32);
    }

    #[test]
    fn duration_sequence_sets_the_note_count() {
        // Three durations 1, 2, 3 sum to six steps = 24 samples at 8 Hz.
        let render = render_ok("bpm=120 step=1b sr=8\n0: 123\n: sine dur=&0 amp=0.5\n");
        assert_eq!(render.samples.len(), 24);
    }

    #[test]
    fn shorter_duration_sequence_cycles_or_holds() {
        // Pitch is four notes; durations 1, 2 cycle, summing to six steps.
        let cycles =
            render_ok("bpm=120 step=1b sr=8\n0: 0123\n1: 12\n: sine pitch=C4+&0 dur=&1 amp=0.5\n");
        assert_eq!(cycles.samples.len(), 24);

        // A trailing `|` holds the final duration: 1, 2, 2, 2 = seven steps.
        let holds =
            render_ok("bpm=120 step=1b sr=8\n0: 0123\n1: 12|\n: sine pitch=C4+&0 dur=&1 amp=0.5\n");
        assert_eq!(holds.samples.len(), 28);
    }

    #[test]
    fn duration_interacts_with_every_parameter_sequence() {
        // Degree 3, transpose 2, amp 4, and dur 3 values: the command is four
        // notes, each one step long here, so 16 samples at 8 Hz.
        let render = render_ok(
            "bpm=120 step=1b sr=8\n0: 000\n1: 00\n2: zz00\n3: 111\n: sine degree=&0 transpose=&1 amp=&2 dur=&3\n",
        );
        assert_eq!(render.samples.len(), 16);
    }

    #[test]
    fn constant_duration_with_a_pitch_sequence_still_counts_notes() {
        // Four pitch values with a constant 1/2-step duration: two steps total.
        let render =
            render_ok("bpm=120 step=1b sr=8\n0: 0123\n: sine pitch=C4+&0 dur=1/2 amp=0.5\n");
        assert_eq!(render.samples.len(), 8);
    }

    #[test]
    fn variable_note_equals_expanded_fixed_steps() {
        // C4 for one step then C#4 for two steps equals C4, C#4, C#4 with a
        // fixed one-step grid: phase is continuous across the longer note.
        let variable =
            render_ok("bpm=120 step=1b sr=8\n0: 12\n1: 01\n: sine pitch=C4+&1 dur=&0 amp=0.5\n");
        let fixed = render_ok("bpm=120 step=1b sr=8\n0: 011\n: sine pitch=C4+&0 amp=0.5\n");
        assert_eq!(variable.samples, fixed.samples);
        assert_eq!(variable.samples.len(), 12);
    }

    #[test]
    fn amp_changes_at_variable_note_boundaries() {
        let variable = render_ok(
            "bpm=120 step=1b sr=8\n0: 12\n1: 01\n2: z8\n: sine pitch=C4+&1 dur=&0 amp=&2\n",
        );
        let fixed = render_ok("bpm=120 step=1b sr=8\n0: 011\n1: z88\n: sine pitch=C4+&0 amp=&1\n");
        assert_eq!(variable.samples, fixed.samples);
    }

    #[test]
    fn rests_consume_their_variable_duration() {
        // A two-step rest then a one-step C4 equals a fixed rest, rest, C4.
        let variable =
            render_ok("bpm=120 step=1b sr=8\n0: 21\n1: .0\n: sine pitch=C4+&1 dur=&0 amp=0.5\n");
        let fixed = render_ok("bpm=120 step=1b sr=8\n0: ..0\n: sine pitch=C4+&0 amp=0.5\n");
        assert_eq!(variable.samples, fixed.samples);
        assert_eq!(variable.samples.len(), 12);
    }

    #[test]
    fn boundaries_use_cumulative_rounding_not_per_note_rounding() {
        // Three 0.3-step notes at one sample per step: per-note rounding would
        // produce no samples, but cumulative rounding keeps round(0.9) = 1.
        let render = render_ok("bpm=60 step=1s sr=1\n0: 333\n: sine dur=&0/10 amp=0.5\n");
        assert_eq!(render.samples.len(), 1);
    }

    #[test]
    fn zero_sample_note_consumes_logical_command_and_pattern_time() {
        // The first pattern's 0.6 s logical duration renders one sample; the
        // next pattern still starts at round(0.6 s * 1 Hz) = 1.
        let render =
            render_ok("bpm=60 step=1s sr=1\n0: 33\n: sine dur=&0/10 amp=0.5\n\n: sine amp=0.5\n");
        assert_eq!(render.samples.len(), 2);
    }

    #[test]
    fn shorter_command_cycles_to_fill_the_pattern() {
        // A one-step command and a two-step command: the pattern lasts two
        // steps, and the shorter command cycles a second note so both lines
        // fill it. The result is a single continuous two-step note at the
        // summed amplitude.
        let concurrent = render_ok(
            "bpm=120 step=1b sr=8\n: sine pitch=C4 amp=0.25 dur=1\n: sine pitch=C4 amp=0.25 dur=2\n",
        );
        let doubled = render_ok("bpm=120 step=1b sr=8\n: sine pitch=C4 amp=0.5 dur=2\n");
        assert_eq!(concurrent.samples, doubled.samples);
        assert_eq!(concurrent.samples.len(), 8);
    }

    #[test]
    fn constant_command_cycles_to_fill_the_pattern() {
        // A four-step command and a one-step constant command: the constant
        // line cycles one note per step to fill the pattern, matching the same
        // line written with an explicit four-step sequence.
        let cycled = render_ok(
            "bpm=120 step=1b sr=8\n0: 0123\n: sine pitch=C4+&0 amp=0.25\n: sine pitch=G3 amp=0.25\n",
        );
        let explicit = render_ok(
            "bpm=120 step=1b sr=8\n0: 0123\n1: 0000\n: sine pitch=C4+&0 amp=0.25\n: sine pitch=G3+&1 amp=0.25\n",
        );
        assert_eq!(cycled.samples, explicit.samples);
        assert_eq!(cycled.samples.len(), 16);
    }

    #[test]
    fn overshooting_cycle_is_clipped_at_the_pattern_end() {
        // A two-step command and a one-and-a-half-step command: the shorter
        // line cycles past the pattern end, and its final note is clipped at
        // the two-step boundary rather than lengthening the pattern.
        let render = render_ok(
            "bpm=120 step=1b sr=8\n: sine pitch=C4 amp=0.25 dur=2\n: sine pitch=C4 amp=0.25 dur=3/2\n",
        );
        let reference = render_ok("bpm=120 step=1b sr=8\n: sine pitch=C4 amp=0.5 dur=2\n");
        assert_eq!(render.samples.len(), 8);
        assert_eq!(render.samples, reference.samples);
    }

    #[test]
    fn shorter_half_step_line_cycles_across_the_pattern() {
        // The composing case: a half-step upper line and a two-step pedal line
        // in the same pattern. The pedal cycles 0, 2, 0, 2, ... so its amp 0.4
        // stays audible after the first second.
        let render = render_ok(
            "bpm=120 step=1b sr=48000\n0: 450.452.451.450.\n1: 02\n: sine pitch=C4+&0 dur=1/2 amp=0.1\n: sine pitch=C3+&1 amp=0.4\n",
        );
        assert_eq!(render.samples.len(), 192_000);
        let after_first_second = render.samples[48_000..]
            .iter()
            .fold(0.0f64, |peak, sample| peak.max(sample.abs()));
        assert!(after_first_second > 0.4, "peak was {after_first_second}");
    }

    #[test]
    fn pattern_duration_is_the_maximum_variable_command_duration() {
        // Command durations 2 and 3 steps: the pattern is three steps (12
        // samples), so the next one-step pattern starts at sample 12.
        let render = render_ok(
            "bpm=120 step=1b sr=8\n0: 2\n1: 3\n: sine pitch=C4 amp=0.2 dur=&0\n: sine pitch=C4 amp=0.2 dur=&1\n\n: sine pitch=C4 amp=0.1 dur=1\n",
        );
        assert_eq!(render.samples.len(), 16);
    }

    #[test]
    fn selected_variable_durations_start_at_zero() {
        assert_selection(
            "bpm=120 step=1b sr=8\n: sine pitch=C4 dur=3 amp=0.5\n/\n: sine pitch=E4 dur=2 amp=0.5\n",
            "bpm=120 step=1b sr=8\n: sine pitch=E4 dur=2 amp=0.5\n",
        );
    }

    #[test]
    fn invalid_durations_are_rejected_with_a_line() {
        for source in [
            ": sine dur=0\n",
            ": sine dur=-1\n",
            ": sine dur=.\n",
            ": sine dur=1/0\n",
            "0: .\n: sine dur=&0\n",
            "0: 1.2\n: sine dur=&0\n",
            ": sine dur=&missing\n",
            ": sine dur=1+\n",
            ": sine dur=1 dur=2\n",
        ] {
            let err = render(source).unwrap_err();
            assert!(err.line.is_some(), "expected a line for {source:?}");
        }

        // A rest-valued duration reports the command's line.
        let err = render("bpm=120\n: sine dur=0\n").unwrap_err();
        assert_eq!(err.line, Some(2));
    }

    #[test]
    fn non_finite_durations_are_rejected() {
        let huge = "9".repeat(400);
        let err = render(&format!(": sine dur={huge}\n")).unwrap_err();
        assert!(err.line.is_some());
    }

    #[test]
    fn boundary_overflow_is_reported() {
        let err = render("step=1s sr=4294967295\n: sine dur=10000000000\n").unwrap_err();
        assert!(err.message.contains("too long"), "{}", err.message);
    }

    #[test]
    fn dur_is_only_supported_for_sine() {
        let evaluator = Evaluator::new();
        let command = Command {
            line: 4,
            prefix: String::new(),
            name: "osc".to_string(),
            params: vec![("dur".to_string(), "2".to_string())],
        };
        let err = evaluator.prepare_command(&command).unwrap_err();
        assert_eq!(err.line, Some(4));
        assert!(err.message.contains("dur"), "{}", err.message);
    }

    // --- Variable namespaces, scopes, and typed bindings ---

    #[test]
    fn global_variables_are_dynamically_evaluated_at_use() {
        // `y` stores `$x` and re-reads the current `x` when it is consumed.
        let dynamic = render_ok("x=1 y=$x x=2\n: sine pitch=C4 transpose=$y amp=0.5\n");
        let expected = render_ok(": sine pitch=C4 transpose=2 amp=0.5\n");
        assert_eq!(dynamic.samples, expected.samples);
    }

    #[test]
    fn later_global_binding_on_one_line_wins() {
        let a = render_ok("x=1 x=2\n: sine pitch=C4 transpose=$x amp=0.5\n");
        let b = render_ok(": sine pitch=C4 transpose=2 amp=0.5\n");
        assert_eq!(a.samples, b.samples);

        // Even a reference written earlier on the line sees the final value.
        let c = render_ok("x=1 y=$x x=2\n: sine pitch=C4 transpose=$y amp=0.5\n");
        assert_eq!(c.samples, b.samples);
    }

    #[test]
    fn global_redefinition_across_lines_affects_later_commands() {
        let sequenced = render_ok(
            "bpm=120 step=1b sr=8\nx=1\n: sine pitch=C4 transpose=$x amp=0.5\n\nx=2\n: sine pitch=C4 transpose=$x amp=0.5\n",
        );
        let first = render_ok("bpm=120 step=1b sr=8\n: sine pitch=C4 transpose=1 amp=0.5\n");
        let second = render_ok("bpm=120 step=1b sr=8\n: sine pitch=C4 transpose=2 amp=0.5\n");
        assert_eq!(&sequenced.samples[..4], &first.samples[..]);
        assert_eq!(&sequenced.samples[4..], &second.samples[..]);
    }

    #[test]
    fn unused_invalid_globals_do_not_fail_until_needed() {
        assert!(render("bad=$missing\n").is_ok());
        assert!(render("bad=1+\n").is_ok());
        assert!(render("bad=$missing\n: sine amp=$bad\n").is_err());
    }

    #[test]
    fn variables_and_slots_share_spellings_but_not_namespaces() {
        let render = render_ok(
            "bpm=120 step=1b sr=8\nx=7\nx: 0123\n: sine pitch=C4+&x transpose=$x amp=0.5\n",
        );
        assert_eq!(render.samples.len(), 16);
    }

    #[test]
    fn command_local_overrides_shadow_globals_without_self_reference() {
        let overridden = render_ok("amp=0.8\n: sine pitch=C4 amp=$amp/2\n");
        let expected = render_ok(": sine pitch=C4 amp=0.4\n");
        assert_eq!(overridden.samples, expected.samples);
    }

    #[test]
    fn local_bindings_are_visible_left_to_right_only() {
        let ordered = render_ok(": sine base=C4 offset=7 pitch=$base+$offset amp=0.5\n");
        let expected = render_ok(": sine pitch=C4+7 amp=0.5\n");
        assert_eq!(ordered.samples, expected.samples);

        // A binding that precedes its dependency cannot see it.
        let err = render(": sine pitch=$base base=C4\n").unwrap_err();
        assert!(
            err.message.contains("undefined variable"),
            "{}",
            err.message
        );
    }

    #[test]
    fn command_local_bindings_disappear_after_the_command() {
        assert!(render("bpm=120 step=1b sr=8\n: sine amp=0.5\n").is_ok());
        let err = render("bpm=120 step=1b sr=8\n: sine amp=0.5\n\n: sine amp=$amp\n").unwrap_err();
        assert!(
            err.message.contains("undefined variable"),
            "{}",
            err.message
        );
    }

    #[test]
    fn duplicate_command_bindings_are_rejected() {
        let err = render(": sine helper=1 helper=2\n").unwrap_err();
        assert!(err.message.contains("duplicate"), "{}", err.message);
    }

    #[test]
    fn undefined_and_circular_variables_are_reported_with_a_backtrace() {
        let err = render("a=$b\nb=$c\n: sine transpose=$a\n").unwrap_err();
        assert!(
            err.message.contains("undefined variable '$c'"),
            "{}",
            err.message
        );
        assert!(err.message.contains("$a"), "{}", err.message);
        assert!(err.message.contains("$b"), "{}", err.message);

        let err = render("a=$b\nb=$a\n: sine transpose=$a\n").unwrap_err();
        assert!(err.message.contains("circular"), "{}", err.message);
        assert!(err.message.contains("$a"), "{}", err.message);
        assert!(err.message.contains("$b"), "{}", err.message);
    }

    #[test]
    fn local_only_and_global_only_policies_are_enforced_at_binding_creation() {
        assert!(render("pitch=C4\n: sine\n").is_err());
        assert!(render("degree=0\n: sine\n").is_err());
        let err = render(": sine sr=8000\n").unwrap_err();
        assert!(err.message.contains("globally"), "{}", err.message);
        assert!(render(": sine ch=1\n").is_err());
        assert!(render(": sine bits=16\n").is_err());
        // Global-or-local names are accepted in both places.
        assert!(render("amp=0.5\n: sine amp=$amp\n").is_ok());
    }

    #[test]
    fn explicit_pitch_and_degree_together_are_rejected_locally() {
        let err = render(": sine pitch=C4 degree=0\n").unwrap_err();
        assert!(
            err.message.contains("mutually exclusive"),
            "{}",
            err.message
        );
        // Forwarding through a helper still binds only one of them.
        assert!(render(": sine p=C4 pitch=$p\n").is_ok());
    }

    #[test]
    fn typed_globals_parse_through_variables() {
        assert!(render("tempo=90\nbpm=$tempo\n: sine\n").is_ok());
        assert!(render("s=0.5s\nstep=$s\n: sine\n").is_ok());
        assert!(render("sc=minor\nscale=$sc\n: sine\n").is_ok());
        assert!(render("r=G3\nroot=$r\n: sine degree=0\n").is_ok());
        assert!(render("m=2\nmode=$m\n: sine degree=0\n").is_ok());
        assert!(render("rate=8000\nsr=$rate\n: sine\n").is_ok());
    }

    #[test]
    fn meaningful_scalar_conversions_are_allowed() {
        // Integer to number.
        assert!(render("n=2\ndur=$n\n: sine\n").is_ok());
        // Exact number to integer.
        assert!(render("ch=2.0\n: sine\n").is_ok());
        assert!(render("mode=1.0\n: sine\n").is_ok());
        assert!(render("sr=8000.0\n: sine\n").is_ok());
        // Non-exact number to integer is rejected.
        assert!(render("mode=1.5\n: sine\n").is_err());
        // String parsing into the expected type.
        assert!(render("p=C#4\n: sine pitch=$p\n").is_ok());
    }

    #[test]
    fn duration_type_requires_a_unit_suffix() {
        assert!(render("s=0.5\nstep=$s\n: sine\n").is_err());
        assert!(render("s=0.5b\nstep=$s\n: sine\n").is_ok());
        assert!(render("s=0.5s\nstep=$s\n: sine\n").is_ok());
    }

    #[test]
    fn scalar_settings_reject_sequence_references() {
        assert!(render("x: 12\nbpm=&x\n: sine\n").is_err());
        assert!(render("x: 12\nmode=&x\n: sine\n").is_err());
        assert!(render("x: 12\nch=&x\n: sine\n").is_err());
    }

    #[test]
    fn sequence_arithmetic_is_element_wise_and_broadcast() {
        let render = render_ok("bpm=120 step=1b sr=8\nlevels: z0\n: sine pitch=C4 amp=&levels/2\n");
        assert_eq!(render.samples.len(), 8);
        assert!(render.samples[..4].iter().any(|&s| s != 0.0));
        assert!(render.samples[4..].iter().all(|&s| s == 0.0));
    }

    #[test]
    fn multiple_sequences_combine_element_wise_and_set_length() {
        let render = render_ok("bpm=120 step=1b sr=8\na: 00\nb: 11\n: sine pitch=C4 amp=&a+&b\n");
        assert_eq!(render.samples.len(), 8);
    }

    #[test]
    fn rests_propagate_through_sequence_arithmetic() {
        let render =
            render_ok("bpm=120 step=1b sr=8\nt: 0.\n: sine pitch=C4 transpose=&t amp=0.5\n");
        assert!(render.samples[4..].iter().all(|&s| s == 0.0));

        // A sequence reached through a variable still contributes its length.
        let render =
            render_ok("bpm=120 step=1b sr=8\nt: 0.0\nx=&t\n: sine pitch=C4 transpose=$x amp=0.5\n");
        assert_eq!(render.samples.len(), 12);
    }

    #[test]
    fn variable_reached_sequences_set_command_length() {
        let direct = render_ok("bpm=120 step=1b sr=8\n0: 0123\n: sine pitch=C4+&0 amp=0.5\n");
        let indirect =
            render_ok("bpm=120 step=1b sr=8\n0: 0123\nx=&0\n: sine pitch=C4+$x amp=0.5\n");
        assert_eq!(direct.samples, indirect.samples);
        assert_eq!(direct.samples.len(), 16);
    }

    #[test]
    fn prefixed_slot_lookup_has_no_unprefixed_fallback() {
        let err = render("c: 1\n:123 sine pitch=C4+&c\n").unwrap_err();
        assert!(
            err.message.contains("undefined slot '123c'"),
            "{}",
            err.message
        );
        assert!(render("123c: 1\n:123 sine pitch=C4+&c\n").is_ok());
        assert!(render("123c: 1\n: sine pitch=C4+&123c\n").is_ok());
    }

    #[test]
    fn unrestricted_prefixes_do_not_affect_variable_lookup() {
        let prefixed = render_ok(
            "bpm=120 step=1b sr=8\nA_bc: 1\nx=7\n:A_b sine pitch=C4+&c transpose=$x amp=0.5\n",
        );
        let expected = render_ok("bpm=120 step=1b sr=8\n: sine pitch=C4+1 transpose=7 amp=0.5\n");
        assert_eq!(prefixed.samples, expected.samples);
    }

    #[test]
    fn old_slot_syntax_is_now_a_variable_reference() {
        // `$0` is variable `0`, not slot `0`.
        let err = render("0: 1\n: sine pitch=C4+$0\n").unwrap_err();
        assert!(
            err.message.contains("undefined variable '$0'"),
            "{}",
            err.message
        );
    }

    #[test]
    fn command_local_settings_affect_only_their_command() {
        // A local tempo override changes only the command that carries it.
        let a = render_ok("bpm=120 step=1b sr=8\n: sine pitch=C4 bpm=60 amp=0.5\n");
        let slow = render_ok("bpm=60 step=1b sr=8\n: sine pitch=C4 amp=0.5\n");
        assert_eq!(a.samples, slow.samples);

        // A following command still uses the global tempo.
        let sequenced = render_ok(
            "bpm=120 step=1b sr=8\n: sine pitch=C4 bpm=60 amp=0.5\n\n: sine pitch=C4 amp=0.5\n",
        );
        assert_eq!(&sequenced.samples[..8], &slow.samples[..]);
        let fast = render_ok("bpm=120 step=1b sr=8\n: sine pitch=C4 amp=0.5\n");
        assert_eq!(&sequenced.samples[8..], &fast.samples[..]);
    }

    #[test]
    fn command_local_scale_root_and_mode_overrides_apply_locally() {
        let local =
            render_ok("bpm=120 step=1b sr=8\n: sine degree=0 scale=minor root=D4 mode=1 amp=0.5\n");
        let global = render_ok(
            "scale=minor root=D4 mode=1\nbpm=120 step=1b sr=8\n: sine degree=0 amp=0.5\n",
        );
        assert_eq!(local.samples, global.samples);
    }

    #[test]
    fn expansion_does_not_add_parentheses() {
        // `x` expands to `1+2`; `1+2*3` is 7, not 9.
        let value =
            render_ok("x=1+2\nbpm=120 step=1b sr=8\n: sine pitch=C4 transpose=$x*3 amp=0.5\n");
        let expected = render_ok("bpm=120 step=1b sr=8\n: sine pitch=C4 transpose=7 amp=0.5\n");
        assert_eq!(value.samples, expected.samples);
    }

    #[test]
    fn sequence_dependencies_reached_through_variables_cycle_and_hold() {
        let direct =
            render_ok("bpm=120 step=1b sr=8\n0: 0123\n1: 12|\n: sine pitch=C4+&0 dur=&1 amp=0.5\n");
        let indirect = render_ok(
            "bpm=120 step=1b sr=8\n0: 0123\n1: 12|\np=&0\nd=&1\n: sine pitch=C4+$p dur=$d amp=0.5\n",
        );
        assert_eq!(direct.samples, indirect.samples);
        assert_eq!(direct.samples.len(), 28);
    }

    #[test]
    fn sequences_cannot_be_bound_directly() {
        // `&x=1` is not an assignment; it is a malformed settings token.
        assert!(render("&x=1\n: sine\n").is_err());
        // A slot definition is the only way to introduce a sequence.
        assert!(render("x: 1\n: sine amp=&x\n").is_ok());
    }
}
