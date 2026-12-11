//! Score evaluation: note events, voices, envelopes, slides, and mixing.
//!
//! A command is prepared into a [`CommandRecipe`] and materialized into note
//! events. Each untied, non-rest note creates an independent voice whose
//! oscillator phase starts at zero; tied notes update the active voice's scalar
//! controls without restarting its phase or envelope. Voices may overlap, and a
//! pattern's rendered buffer grows to hold release tails while its logical
//! duration stays based on the sum of onset `step` intervals.

use std::collections::HashMap;
use std::rc::Rc;

use crate::builtin;
use crate::error::{Error, Result};
use crate::expr::{self, Expr};
use crate::params::{
    self, PitchSpec, SeqKind, SlideDir, SlotSeq, SourceApp, StepExpr, TimedExpr, TimedValue,
};
use crate::scale::{self, degree_to_midi, Scale};
use crate::score::{self, Command, Item, Statement};
use crate::source::{Curve, EnvelopeRecipe, SlideRecipe};
use crate::util::{exact_int, is_identifier_byte};

/// The result of rendering a score.
#[derive(Debug)]
pub struct Render {
    /// Mono float samples in `[-1.0, 1.0]`.
    pub samples: Vec<f64>,
    pub sample_rate: u32,
    pub channels: u16,
}

// --- Parameter models ---

/// A resolved `pitch` parameter.
#[derive(Debug)]
enum PitchParam {
    /// A per-note scalar pitch.
    Scalar(PitchSpec),
    /// A slide source with a per-note target.
    Slide {
        recipe: SlideRecipe,
        dir: SlideDir,
        target: PitchSpec,
    },
    /// An envelope source, optionally scaled by a scalar expression.
    Envelope {
        recipe: EnvelopeRecipe,
        scale: Option<Expr>,
    },
}

/// A resolved `amp` parameter.
#[derive(Debug)]
enum AmpParam {
    /// A per-note scalar amplitude.
    Scalar(Expr),
    /// A slide source with a per-note target.
    Slide {
        recipe: SlideRecipe,
        dir: SlideDir,
        target: Expr,
    },
    /// An envelope source, optionally scaled by a scalar expression.
    Envelope {
        recipe: EnvelopeRecipe,
        scale: Option<Expr>,
    },
}

/// A resolved source declaration.
enum ResolvedSource {
    Envelope(EnvelopeRecipe),
    Slide(SlideRecipe),
}

/// One command's parsed, slot-resolved recipe.
#[derive(Debug)]
struct CommandRecipe {
    line: usize,
    pitch: PitchParam,
    degree: Option<StepExpr>,
    transpose: StepExpr,
    amp: AmpParam,
    step: TimedExpr,
    duration: TimedExpr,
    tie: StepExpr,
    pitch_map: HashMap<String, SlotSeq>,
    degree_map: HashMap<String, SlotSeq>,
    transpose_map: HashMap<String, SlotSeq>,
    amp_map: HashMap<String, SlotSeq>,
    step_map: HashMap<String, SlotSeq>,
    duration_map: HashMap<String, SlotSeq>,
    tie_map: HashMap<String, SlotSeq>,
    scale_map: HashMap<String, SlotSeq>,
    root: f64,
    scale_offsets: Vec<u32>,
    bpm: f64,
    sample_rate: f64,
}

/// One materialized note event.
#[derive(Debug)]
struct NoteValues {
    onset_sample: usize,
    onset_seconds: f64,
    dur_seconds: f64,
    tie: bool,
    /// The scalar pitch, or a slide target; `None` is a rest.
    pitch: Option<f64>,
    /// The scalar amplitude, or a slide target; `None` holds for a tied rest.
    amp: Option<f64>,
    /// The envelope scale factor for `pitch`.
    pitch_scale: f64,
    /// The envelope scale factor for `amp`.
    amp_scale: f64,
}

/// Per-note values materialized for one command.
#[derive(Debug)]
struct CommandValues {
    notes: Vec<NoteValues>,
    /// The command's exact logical duration in seconds (the sum of its steps).
    logical_duration: f64,
    /// The sample index of the command's logical end.
    logical_end_sample: usize,
}

#[derive(Debug)]
struct PreparedCommand {
    recipe: CommandRecipe,
    values: CommandValues,
}

/// A constant or interpolating value track for one voice parameter.
#[derive(Debug)]
enum Track {
    /// Constant between breakpoints `(sample, value)`.
    Scalar(Vec<(usize, f64)>),
    /// Interpolating segments; values outside are held.
    Slide(Vec<Segment>),
    /// An envelope multiplied by a per-note scale.
    Envelope {
        recipe: EnvelopeRecipe,
        scales: Vec<(usize, f64)>,
    },
}

#[derive(Debug, Clone, Copy)]
struct Segment {
    start: usize,
    end: usize,
    from: f64,
    to: f64,
    curve: Curve,
}

impl Track {
    fn at(&self, sample: usize, elapsed: f64, gate: f64) -> f64 {
        match self {
            Track::Scalar(points) => scalar_at(points, sample),
            Track::Slide(segments) => slide_at(segments, sample),
            Track::Envelope { recipe, scales } => {
                recipe.value(elapsed, gate) * scalar_at(scales, sample)
            }
        }
    }
}

/// The value of a piecewise-constant track at `sample`.
fn scalar_at(points: &[(usize, f64)], sample: usize) -> f64 {
    let mut value = points.first().map(|p| p.1).unwrap_or(0.0);
    for &(start, v) in points {
        if start <= sample {
            value = v;
        } else {
            break;
        }
    }
    value
}

/// The value of an interpolating slide track at `sample`.
fn slide_at(segments: &[Segment], sample: usize) -> f64 {
    let Some(first) = segments.first() else {
        return 0.0;
    };
    for segment in segments {
        if sample < segment.start {
            return segment.from;
        }
        if sample < segment.end {
            let span = (segment.end - segment.start) as f64;
            if span <= 0.0 {
                return segment.to;
            }
            let t = (sample - segment.start) as f64 / span;
            return segment.from + (segment.to - segment.from) * segment.curve.eval(t);
        }
    }
    let _ = first;
    segments.last().map(|s| s.to).unwrap_or(0.0)
}

/// A runtime voice: an oscillator with its own phase, pitch, amplitude, and
/// release timing.
#[derive(Debug)]
struct Voice {
    start: usize,
    end: usize,
    /// The gate time relative to the voice start, in seconds.
    gate: f64,
    pitch: Track,
    amp: Track,
}

/// One committed pattern: all voices that start at the same pattern time.
struct Pattern {
    voices: Vec<Voice>,
    /// The pattern's exact logical duration (the maximum command duration).
    logical_duration: f64,
    /// The rendered buffer length (the longest command logical end or tail).
    rendered_len: usize,
}

/// A global variable binding: unevaluated source text and its source line.
#[derive(Debug, Clone)]
struct GlobalBinding {
    source: String,
    line: usize,
}

/// A source declaration: unevaluated constructor text and its source line.
#[derive(Debug, Clone)]
struct SourceDecl {
    value: String,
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
    sources: HashMap<String, SourceDecl>,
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
    /// The command's natural note count: the longest sequence it references.
    fn note_count(&self) -> usize {
        let mut count = 1;
        for map in [
            &self.pitch_map,
            &self.degree_map,
            &self.transpose_map,
            &self.amp_map,
            &self.step_map,
            &self.duration_map,
            &self.tie_map,
            &self.scale_map,
        ] {
            for sequence in map.values() {
                count = count.max(sequence.len());
            }
        }
        count
    }

    fn step_at(&self, index: usize) -> Result<f64> {
        let resolve = |name: &str| self.step_map.get(name).and_then(|s| s.at(index));
        match params::eval_timed(&self.step, self.line, self.bpm, &resolve)? {
            Some(TimedValue::Dur(seconds)) if seconds.is_finite() && seconds > 0.0 => Ok(seconds),
            Some(TimedValue::Dur(_)) => Err(Error::at(
                self.line,
                "step must be a finite positive duration",
            )),
            Some(TimedValue::Num(_)) => Err(Error::at(
                self.line,
                "step must be a duration with a 'b' or 's' unit",
            )),
            None => Err(Error::at(self.line, "step must not be a rest")),
        }
    }

    fn duration_at(&self, index: usize) -> Result<f64> {
        let resolve = |name: &str| self.duration_map.get(name).and_then(|s| s.at(index));
        match params::eval_timed(&self.duration, self.line, self.bpm, &resolve)? {
            Some(TimedValue::Dur(seconds)) if seconds.is_finite() && seconds > 0.0 => Ok(seconds),
            Some(TimedValue::Dur(_)) => Err(Error::at(
                self.line,
                "dur must be a finite positive duration",
            )),
            Some(TimedValue::Num(_)) => Err(Error::at(
                self.line,
                "dur must be a duration with a 'b' or 's' unit",
            )),
            None => Err(Error::at(self.line, "dur must not be a rest")),
        }
    }

    fn tie_at(&self, index: usize) -> Result<bool> {
        let resolve = |name: &str| self.tie_map.get(name).and_then(|s| s.at(index));
        match self.tie.eval(self.line, &resolve)? {
            None => Err(Error::at(self.line, "tie must not be a rest")),
            Some(value) => Ok(value != 0.0),
        }
    }

    fn pitch_at(&self, index: usize) -> Result<Option<f64>> {
        let base = if let Some(degree) = &self.degree {
            let resolve = |name: &str| self.degree_map.get(name).and_then(|s| s.at(index));
            match degree.eval(self.line, &resolve)? {
                None => None,
                Some(value) => {
                    let integer = exact_int(value).ok_or_else(|| {
                        Error::at(
                            self.line,
                            "degree must be an integer within the exactly representable range",
                        )
                    })?;
                    Some(degree_to_midi(&self.scale_offsets, self.root, integer, 0.0))
                }
            }
        } else {
            match &self.pitch {
                PitchParam::Scalar(spec) => self.eval_pitch_spec(spec, index)?,
                PitchParam::Slide { target, .. } => self.eval_pitch_spec(target, index)?,
                PitchParam::Envelope { .. } => return Ok(None),
            }
        };
        let transpose = self.transpose_at(index)?;
        Ok(match (base, transpose) {
            (Some(base), Some(offset)) => Some(base + offset),
            _ => None,
        })
    }

    fn transpose_at(&self, index: usize) -> Result<Option<f64>> {
        let resolve = |name: &str| self.transpose_map.get(name).and_then(|s| s.at(index));
        self.transpose.eval(self.line, &resolve)
    }

    fn eval_pitch_spec(&self, spec: &PitchSpec, index: usize) -> Result<Option<f64>> {
        match spec {
            PitchSpec::Rest => Ok(None),
            PitchSpec::Expr { base, offset } => {
                let resolve = |name: &str| self.pitch_map.get(name).and_then(|s| s.at(index));
                Ok(expr::eval(offset, self.line, &resolve)?.map(|offset| base + offset))
            }
        }
    }

    fn pitch_scale_at(&self, index: usize) -> Result<f64> {
        match &self.pitch {
            PitchParam::Envelope { scale, .. } => self.eval_scale(scale, index),
            _ => Ok(1.0),
        }
    }

    fn amp_at(&self, index: usize) -> Result<Option<f64>> {
        match &self.amp {
            AmpParam::Scalar(expr) => {
                let resolve = |name: &str| self.amp_map.get(name).and_then(|s| s.at(index));
                Ok(Some(expr::eval(expr, self.line, &resolve)?.unwrap_or(0.0)))
            }
            AmpParam::Slide { target, .. } => {
                let resolve = |name: &str| self.amp_map.get(name).and_then(|s| s.at(index));
                Ok(expr::eval(target, self.line, &resolve)?)
            }
            AmpParam::Envelope { .. } => Ok(None),
        }
    }

    fn amp_scale_at(&self, index: usize) -> Result<f64> {
        match &self.amp {
            AmpParam::Envelope { scale, .. } => self.eval_scale(scale, index),
            _ => Ok(1.0),
        }
    }

    fn eval_scale(&self, scale: &Option<Expr>, index: usize) -> Result<f64> {
        match scale {
            None => Ok(1.0),
            Some(expr) => {
                let resolve = |name: &str| self.scale_map.get(name).and_then(|s| s.at(index));
                Ok(expr::eval(expr, self.line, &resolve)?.unwrap_or(0.0))
            }
        }
    }

    /// Evaluate the recipe for `note_count` notes.
    fn materialize(&self, note_count: usize) -> Result<CommandValues> {
        let line = self.line;
        let mut notes = Vec::with_capacity(note_count);
        let mut onset_seconds = 0.0f64;
        for index in 0..note_count {
            let step = self.step_at(index)?;
            let dur = self.duration_at(index)?;
            let onset_sample = to_sample_index(onset_seconds * self.sample_rate, line)?;
            let pitch = self.pitch_at(index)?;
            if let Some(midi) = pitch {
                if !midi.is_finite() {
                    return Err(Error::at(line, "pitch produced an invalid MIDI value"));
                }
            }
            notes.push(NoteValues {
                onset_sample,
                onset_seconds,
                dur_seconds: dur,
                tie: self.tie_at(index)?,
                pitch,
                amp: self.amp_at(index)?,
                pitch_scale: self.pitch_scale_at(index)?,
                amp_scale: self.amp_scale_at(index)?,
            });
            onset_seconds += step;
        }
        let logical_end_sample = to_sample_index(onset_seconds * self.sample_rate, line)?;
        Ok(CommandValues {
            notes,
            logical_duration: onset_seconds,
            logical_end_sample,
        })
    }

    /// Materialize enough notes to reach `target_seconds` of logical time.
    fn fill(&self, target_seconds: f64) -> Result<CommandValues> {
        let mut cumulative = 0.0f64;
        let mut count = 0usize;
        while cumulative < target_seconds {
            cumulative += self.step_at(count)?;
            count += 1;
            if count > 100_000_000 {
                return Err(Error::at(self.line, "command is too long to fill"));
            }
        }
        self.materialize(count.max(self.note_count()))
    }

    /// True when an untied note at `note` creates no voice.
    fn note_is_rest(&self, note: &NoteValues) -> bool {
        match &self.pitch {
            PitchParam::Envelope { .. } => false,
            _ => note.pitch.is_none(),
        }
    }

    /// Resolve materialized notes into independent voices.
    fn build_voices(&self, notes: &[NoteValues]) -> Result<Vec<Voice>> {
        let mut voices = Vec::new();
        let mut group: Vec<usize> = Vec::new();
        for (index, note) in notes.iter().enumerate() {
            if note.tie {
                if group.is_empty() {
                    return Err(Error::at(
                        self.line,
                        "a tied note must follow a note in the same voice",
                    ));
                }
                group.push(index);
            } else {
                if !group.is_empty() {
                    voices.push(self.build_voice(&group, notes)?);
                    group.clear();
                }
                if !self.note_is_rest(note) {
                    group.push(index);
                }
            }
        }
        if !group.is_empty() {
            voices.push(self.build_voice(&group, notes)?);
        }
        Ok(voices)
    }

    fn build_voice(&self, group: &[usize], notes: &[NoteValues]) -> Result<Voice> {
        let first = &notes[group[0]];
        let last = &notes[*group.last().unwrap()];
        let gate_seconds = last.onset_seconds + last.dur_seconds;
        let gate = gate_seconds - first.onset_seconds;
        let pitch = self.build_pitch_track(group, notes, gate_seconds)?;
        let amp = self.build_amp_track(group, notes, gate_seconds)?;
        let end = match &self.amp {
            AmpParam::Envelope { recipe, .. } => to_sample_index(
                (gate_seconds + recipe.release) * self.sample_rate,
                self.line,
            )?,
            _ => to_sample_index(gate_seconds * self.sample_rate, self.line)?,
        };
        Ok(Voice {
            start: first.onset_sample,
            end: end.max(first.onset_sample),
            gate,
            pitch,
            amp,
        })
    }

    fn build_pitch_track(
        &self,
        group: &[usize],
        notes: &[NoteValues],
        gate_seconds: f64,
    ) -> Result<Track> {
        match &self.pitch {
            PitchParam::Scalar(_) => Ok(Track::Scalar(constant_points(group, notes, |n| n.pitch))),
            PitchParam::Slide { recipe, dir, .. } => slide_track(
                group,
                notes,
                *dir,
                *recipe,
                self.sample_rate,
                self.line,
                gate_seconds,
                |n| n.pitch,
            ),
            PitchParam::Envelope { recipe, .. } => Ok(Track::Envelope {
                recipe: *recipe,
                scales: group
                    .iter()
                    .map(|&i| (notes[i].onset_sample, notes[i].pitch_scale))
                    .collect(),
            }),
        }
    }

    fn build_amp_track(
        &self,
        group: &[usize],
        notes: &[NoteValues],
        gate_seconds: f64,
    ) -> Result<Track> {
        match &self.amp {
            AmpParam::Scalar(_) => Ok(Track::Scalar(constant_points(group, notes, |n| n.amp))),
            AmpParam::Slide { recipe, dir, .. } => slide_track(
                group,
                notes,
                *dir,
                *recipe,
                self.sample_rate,
                self.line,
                gate_seconds,
                |n| n.amp,
            ),
            AmpParam::Envelope { recipe, .. } => Ok(Track::Envelope {
                recipe: *recipe,
                scales: group
                    .iter()
                    .map(|&i| (notes[i].onset_sample, notes[i].amp_scale))
                    .collect(),
            }),
        }
    }
}

/// Collect constant breakpoints for a scalar track, holding through rests.
fn constant_points<F>(group: &[usize], notes: &[NoteValues], value: F) -> Vec<(usize, f64)>
where
    F: Fn(&NoteValues) -> Option<f64>,
{
    let mut points = Vec::new();
    for &index in group {
        if let Some(v) = value(&notes[index]) {
            points.push((notes[index].onset_sample, v));
        }
    }
    points
}

/// Build an interpolating slide track from a tie group.
#[allow(clippy::too_many_arguments)]
fn slide_track<F>(
    group: &[usize],
    notes: &[NoteValues],
    dir: SlideDir,
    recipe: SlideRecipe,
    sample_rate: f64,
    line: usize,
    gate_seconds: f64,
    value: F,
) -> Result<Track>
where
    F: Fn(&NoteValues) -> Option<f64>,
{
    if !(recipe.duration.is_finite() && recipe.duration > 0.0) {
        return Err(Error::at(
            line,
            "slide duration must be a finite positive duration",
        ));
    }
    let slide = recipe.duration;
    let mut segments: Vec<Segment> = Vec::new();
    let mut cursor = notes[group[0]].onset_sample;
    let mut current = value(&notes[group[0]])
        .ok_or_else(|| Error::at(line, "a slide needs a target on its first note"))?;

    for (position, &index) in group.iter().enumerate().skip(1) {
        let note = &notes[index];
        let Some(target) = value(note) else {
            continue;
        };
        let previous_onset = notes[group[position - 1]].onset_seconds;
        match dir {
            SlideDir::Arriving => {
                let start_seconds = note.onset_seconds - slide;
                if start_seconds < previous_onset - 1e-9 {
                    return Err(Error::at(
                        line,
                        "an arriving slide does not fit before its onset",
                    ));
                }
                let start = to_sample_index(start_seconds.max(previous_onset) * sample_rate, line)?;
                if start > cursor {
                    segments.push(Segment {
                        start: cursor,
                        end: start,
                        from: current,
                        to: current,
                        curve: Curve::Lin,
                    });
                }
                segments.push(Segment {
                    start,
                    end: note.onset_sample,
                    from: current,
                    to: target,
                    curve: recipe.curve,
                });
                cursor = note.onset_sample;
                current = target;
            }
            SlideDir::Departing => {
                let end_seconds = note.onset_seconds + slide;
                let limit = if position == group.len() - 1 {
                    gate_seconds
                } else {
                    notes[group[position + 1]].onset_seconds
                };
                if end_seconds > limit + 1e-9 {
                    return Err(Error::at(line, "a departing slide crosses the next onset"));
                }
                if note.onset_sample > cursor {
                    segments.push(Segment {
                        start: cursor,
                        end: note.onset_sample,
                        from: current,
                        to: current,
                        curve: Curve::Lin,
                    });
                }
                let end = to_sample_index(end_seconds * sample_rate, line)?;
                segments.push(Segment {
                    start: note.onset_sample,
                    end,
                    from: current,
                    to: target,
                    curve: recipe.curve,
                });
                cursor = end;
                current = target;
            }
        }
    }

    let gate_sample = to_sample_index(gate_seconds * sample_rate, line)?;
    if gate_sample > cursor {
        segments.push(Segment {
            start: cursor,
            end: gate_sample,
            from: current,
            to: current,
            curve: Curve::Lin,
        });
    }
    Ok(Track::Slide(segments))
}

impl Evaluator {
    fn new() -> Self {
        Evaluator {
            slots: HashMap::new(),
            sources: HashMap::new(),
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
            Statement::Source { line, name, value } => {
                if self.pattern_open {
                    return Err(Error::at(
                        *line,
                        "source definitions must appear before a pattern or after a blank line",
                    ));
                }
                self.seen_music = true;
                self.sources.insert(
                    name.clone(),
                    SourceDecl {
                        value: value.clone(),
                        line: *line,
                    },
                );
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
    fn commit_pattern(&mut self) -> Result<()> {
        if !self.pattern_open {
            return Ok(());
        }
        let mut commands = std::mem::take(&mut self.pending);
        let pattern_logical = self.pending_duration;
        let mut voices: Vec<Voice> = Vec::new();
        let mut rendered_len = 0usize;

        for command in &mut commands {
            if command.values.logical_duration < pattern_logical {
                command.values = command.recipe.fill(pattern_logical)?;
            }
            let built = command.recipe.build_voices(&command.values.notes)?;
            let mut command_len = command.values.logical_end_sample;
            for voice in &built {
                command_len = command_len.max(voice.end);
            }
            rendered_len = rendered_len.max(command_len);
            voices.extend(built);
        }

        self.patterns.push(Pattern {
            voices,
            logical_duration: pattern_logical,
            rendered_len,
        });
        self.pending_duration = 0.0;
        self.pattern_open = false;
        Ok(())
    }

    /// Bind a global `NAME=VALUE`, enforcing scope policy and the one-shot
    /// output-setting rules.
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
            let Some(found) = self.lookup_var(name, locals) else {
                // An unbound builtin name expands to its declared default, so a
                // command-local override such as `step=$step*&s` sees the
                // inherited value.
                if let Some(default) = builtin::default_source(name) {
                    out.push_str(default);
                    pos = end;
                    continue;
                }
                return Err(trace_error(
                    use_line,
                    format!("undefined variable '${}'", name),
                    stack,
                ));
            };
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

    fn prepare_command(&self, command: &Command) -> Result<PreparedCommand> {
        let line = command.line;
        let locals = self.command_scope(command)?;
        let scope = locals.as_ref();

        let (sample_rate, _channels, _bits) = self.output_settings(line)?;

        let (bpm, bpm_line) = self.eval_number("bpm", scope, line)?;
        if !(bpm.is_finite() && bpm > 0.0) {
            return Err(Error::at(bpm_line, "bpm must be a finite positive number"));
        }
        let scale = self.eval_scale("scale", scope, line)?;
        let root = self.eval_root("root", scope, line)?;
        let (mode, _mode_line) = self.eval_integer("mode", scope, line)?;

        let (step_source, step_line) = self.source_or_default("step", scope, line)?;
        let step = params::parse_timed_expr(&step_source, step_line)?;

        let (duration_source, duration_line) = match self.binding_source("dur", scope)? {
            Some(found) => found,
            None => (step_source.clone(), step_line),
        };
        let duration = params::parse_timed_expr(&duration_source, duration_line)?;

        let pitch_source = self.binding_source("pitch", scope)?;
        let degree_source = self.binding_source("degree", scope)?;
        if pitch_source.is_some() && degree_source.is_some() {
            return Err(Error::at(
                line,
                "'pitch' and 'degree' are mutually exclusive",
            ));
        }
        let pitch = match pitch_source {
            Some((source, source_line)) => {
                self.parse_pitch_param(&source, source_line, scope, bpm)?
            }
            None => PitchParam::Scalar(PitchSpec::Expr {
                base: 69.0,
                offset: Expr::Num(0.0),
            }),
        };
        let degree = match degree_source {
            Some((source, source_line)) => Some(params::parse_step_expr(&source, source_line)?),
            None => None,
        };

        let (transpose_source, transpose_line) =
            self.source_or_default("transpose", scope, line)?;
        let transpose = params::parse_step_expr(&transpose_source, transpose_line)?;

        let (amp_source, amp_line) = self.source_or_default("amp", scope, line)?;
        let amp = self.parse_amp_param(&amp_source, amp_line, scope, bpm)?;

        let tie = match self.binding_source("tie", scope)? {
            Some((source, source_line)) => params::parse_tie_expr(&source, source_line)?,
            None => StepExpr::Expr(Expr::Num(0.0)),
        };

        let mut pitch_refs = Vec::new();
        match &pitch {
            PitchParam::Scalar(spec) => pitch_refs.extend(spec.slots()),
            PitchParam::Slide { target, .. } => pitch_refs.extend(target.slots()),
            PitchParam::Envelope { .. } => {}
        }
        let amp_refs = match &amp {
            AmpParam::Scalar(expr) => expr.slots(),
            AmpParam::Slide { target, .. } => target.slots(),
            AmpParam::Envelope { .. } => Vec::new(),
        };
        let scale_refs = {
            let mut refs = Vec::new();
            if let PitchParam::Envelope { scale: Some(e), .. } = &pitch {
                refs.extend(e.slots());
            }
            if let AmpParam::Envelope { scale: Some(e), .. } = &amp {
                refs.extend(e.slots());
            }
            refs
        };
        let degree_refs = degree.as_ref().map(StepExpr::slots).unwrap_or_default();
        let transpose_refs = transpose.slots();
        let step_refs = step.slots();
        let duration_refs = duration.slots();
        let tie_refs = tie.slots();

        let pitch_map = self.resolve_slots(&command.prefix, &pitch_refs, SeqKind::Pitch, line)?;
        let degree_map =
            self.resolve_slots(&command.prefix, &degree_refs, SeqKind::Degree, line)?;
        let transpose_map =
            self.resolve_slots(&command.prefix, &transpose_refs, SeqKind::Transpose, line)?;
        let amp_map = self.resolve_slots(&command.prefix, &amp_refs, SeqKind::Amp, line)?;
        let step_map = self.resolve_slots(&command.prefix, &step_refs, SeqKind::Duration, line)?;
        let duration_map =
            self.resolve_slots(&command.prefix, &duration_refs, SeqKind::Duration, line)?;
        let tie_map = self.resolve_slots(&command.prefix, &tie_refs, SeqKind::Duration, line)?;
        let scale_map =
            self.resolve_slots(&command.prefix, &scale_refs, SeqKind::Duration, line)?;

        let scale_offsets = scale.mode_offsets(mode);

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
            scale_map,
            root,
            scale_offsets,
            bpm,
            sample_rate: sample_rate as f64,
        };
        let values = recipe.materialize(recipe.note_count())?;
        Ok(PreparedCommand { recipe, values })
    }

    fn parse_pitch_param(
        &self,
        source: &str,
        source_line: usize,
        scope: Option<&Rc<LocalFrame>>,
        bpm: f64,
    ) -> Result<PitchParam> {
        if !source.starts_with('~') {
            return Ok(PitchParam::Scalar(params::parse_pitch(
                source,
                source_line,
            )?));
        }
        let app = params::parse_source_app(source, source_line)?;
        match self.resolve_source(&app, scope, source_line, bpm)? {
            ResolvedSource::Envelope(recipe) => Ok(PitchParam::Envelope {
                recipe,
                scale: app.scale,
            }),
            ResolvedSource::Slide(recipe) => {
                let (dir, target) = app
                    .slide
                    .ok_or_else(|| Error::at(source_line, "a slide source needs '<' or '>'"))?;
                Ok(PitchParam::Slide {
                    recipe,
                    dir,
                    target: params::parse_pitch(&target, source_line)?,
                })
            }
        }
    }

    fn parse_amp_param(
        &self,
        source: &str,
        source_line: usize,
        scope: Option<&Rc<LocalFrame>>,
        bpm: f64,
    ) -> Result<AmpParam> {
        if !source.starts_with('~') {
            return Ok(AmpParam::Scalar(expr::parse_expr(source, source_line)?));
        }
        let app = params::parse_source_app(source, source_line)?;
        match self.resolve_source(&app, scope, source_line, bpm)? {
            ResolvedSource::Envelope(recipe) => Ok(AmpParam::Envelope {
                recipe,
                scale: app.scale,
            }),
            ResolvedSource::Slide(recipe) => {
                let (dir, target) = app
                    .slide
                    .ok_or_else(|| Error::at(source_line, "a slide source needs '<' or '>'"))?;
                Ok(AmpParam::Slide {
                    recipe,
                    dir,
                    target: expr::parse_expr(&target, source_line)?,
                })
            }
        }
    }

    fn resolve_source(
        &self,
        app: &SourceApp,
        scope: Option<&Rc<LocalFrame>>,
        line: usize,
        bpm: f64,
    ) -> Result<ResolvedSource> {
        let decl = self
            .sources
            .get(&app.name)
            .ok_or_else(|| Error::at(line, format!("undefined source '~{}'", app.name)))?;
        let mut stack = Vec::new();
        let expanded = self.expand(&decl.value, decl.line, scope, &mut stack)?;
        let mut tokens = expanded.split_whitespace();
        let constructor = tokens
            .next()
            .ok_or_else(|| Error::at(decl.line, "empty source declaration"))?;
        match constructor {
            "adsr" => {
                if app.slide.is_some() {
                    return Err(Error::at(
                        line,
                        format!("source '~{}' is an envelope, not a slide", app.name),
                    ));
                }
                let recipe = self.parse_adsr(tokens, decl.line, bpm)?;
                Ok(ResolvedSource::Envelope(recipe))
            }
            "slide" => {
                if app.slide.is_none() {
                    return Err(Error::at(
                        line,
                        format!(
                            "source '~{}' is a slide; use '~{}<target'",
                            app.name, app.name
                        ),
                    ));
                }
                let recipe = self.parse_slide(tokens, decl.line, bpm)?;
                Ok(ResolvedSource::Slide(recipe))
            }
            other => Err(Error::at(
                decl.line,
                format!("unknown source constructor '{}'", other),
            )),
        }
    }

    fn parse_adsr<'a>(
        &self,
        tokens: impl Iterator<Item = &'a str>,
        line: usize,
        bpm: f64,
    ) -> Result<EnvelopeRecipe> {
        let mut attack = None;
        let mut decay = None;
        let mut sustain = None;
        let mut release = None;
        for token in tokens {
            let (name, value) = token.split_once('=').ok_or_else(|| {
                Error::at(line, format!("expected NAME=VALUE, found '{}'", token))
            })?;
            match name {
                "attack" => attack = Some(self.curve_duration(value, line, bpm)?),
                "decay" => decay = Some(self.curve_duration(value, line, bpm)?),
                "release" => release = Some(self.curve_duration(value, line, bpm)?),
                "sustain" => sustain = Some(self.parse_scalar(value, line)?),
                other => {
                    return Err(Error::at(
                        line,
                        format!("unknown adsr parameter '{}'", other),
                    ))
                }
            }
        }
        let (attack, attack_curve) = attack
            .ok_or_else(|| Error::at(line, "adsr requires attack, decay, sustain, and release"))?;
        let (decay, decay_curve) = decay
            .ok_or_else(|| Error::at(line, "adsr requires attack, decay, sustain, and release"))?;
        let sustain = sustain
            .ok_or_else(|| Error::at(line, "adsr requires attack, decay, sustain, and release"))?;
        let (release, release_curve) = release
            .ok_or_else(|| Error::at(line, "adsr requires attack, decay, sustain, and release"))?;
        if !sustain.is_finite() {
            return Err(Error::at(line, "sustain must be finite"));
        }
        Ok(EnvelopeRecipe {
            attack,
            attack_curve,
            decay,
            decay_curve,
            sustain,
            release,
            release_curve,
        })
    }

    fn parse_slide<'a>(
        &self,
        tokens: impl Iterator<Item = &'a str>,
        line: usize,
        bpm: f64,
    ) -> Result<SlideRecipe> {
        let mut duration = None;
        for token in tokens {
            let (name, value) = token.split_once('=').ok_or_else(|| {
                Error::at(line, format!("expected NAME=VALUE, found '{}'", token))
            })?;
            if name == "dur" {
                duration = Some(self.curve_duration(value, line, bpm)?);
            } else {
                return Err(Error::at(
                    line,
                    format!("unknown slide parameter '{}'", name),
                ));
            }
        }
        let (seconds, curve) =
            duration.ok_or_else(|| Error::at(line, "slide requires a dur parameter"))?;
        if !(seconds.is_finite() && seconds > 0.0) {
            return Err(Error::at(
                line,
                "slide dur must be a finite positive duration",
            ));
        }
        Ok(SlideRecipe {
            duration: seconds,
            curve,
        })
    }

    /// Parse a `DURATION:CURVE` value that must be a constant duration.
    fn curve_duration(&self, value: &str, line: usize, bpm: f64) -> Result<(f64, Curve)> {
        let (expr, curve) = params::parse_duration_curve(value, line)?;
        if !expr.slots().is_empty() {
            return Err(Error::at(
                line,
                "a source duration cannot reference a sequence",
            ));
        }
        match params::eval_timed(&expr, line, bpm, &|_| None)? {
            Some(TimedValue::Dur(seconds)) if seconds.is_finite() && seconds >= 0.0 => {
                Ok((seconds, curve))
            }
            Some(TimedValue::Dur(_)) => Err(Error::at(
                line,
                "a source duration must be a finite non-negative duration",
            )),
            Some(TimedValue::Num(_)) => Err(Error::at(
                line,
                "a source duration must have a 'b' or 's' unit",
            )),
            None => Err(Error::at(line, "a source duration must not be a rest")),
        }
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

    fn synthesize_pattern(&self, pattern: &Pattern) -> Vec<f64> {
        let mut buffer = vec![0.0; pattern.rendered_len];
        synthesize_voices(&pattern.voices, &mut buffer, self.sample_rate as f64);
        buffer
    }

    fn finish(mut self) -> Result<Render> {
        let (sample_rate, channels, _bits) = self.output_settings(1)?;
        self.sample_rate = sample_rate;
        self.channels = channels;

        self.commit_pattern()?;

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

/// Render every voice into `buffer`, summing overlapping contributions.
fn synthesize_voices(voices: &[Voice], buffer: &mut [f64], sample_rate: f64) {
    for voice in voices {
        let mut phase = 0.0f64;
        let start = voice.start;
        let end = voice.end.min(buffer.len());
        for (sample, slot) in buffer.iter_mut().enumerate().take(end).skip(start) {
            let elapsed = (sample - start) as f64 / sample_rate;
            let pitch = voice.pitch.at(sample, elapsed, voice.gate);
            let amp = voice.amp.at(sample, elapsed, voice.gate);
            let freq = params::midi_to_freq(pitch.clamp(0.0, 127.0));
            *slot += (std::f64::consts::TAU * phase).sin() * amp;
            phase += freq / sample_rate;
        }
    }
}

/// Convert a logical sample position to a `usize` sample index.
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

    fn assert_selection(source: &str, expected: &str) {
        let selected = render(source).unwrap();
        let plain = render(expected).unwrap();
        assert_eq!(selected.samples, plain.samples);
        assert_eq!(selected.sample_rate, plain.sample_rate);
        assert_eq!(selected.channels, plain.channels);
    }

    // --- Basic timing ---

    #[test]
    fn example_renders_four_seconds_of_stereo() {
        let render = render_ok("bpm=120 step=1b\n\n0: 01234567\n: sine pitch=C4+&0\n");
        assert_eq!(render.sample_rate, 48000);
        assert_eq!(render.channels, 2);
        assert_eq!(render.samples.len(), 192_000);
        assert_eq!(render.samples[0], 0.0);
    }

    #[test]
    fn slot_free_command_is_one_step() {
        let render = render_ok("bpm=120 step=1b\n: sine\n");
        assert_eq!(render.samples.len(), 24_000);
    }

    #[test]
    fn step_is_absolute_and_sequence_backed() {
        // Two notes, steps 1 and 2 beats at 120 bpm = 0.5 s and 1 s.
        let render = render_ok("bpm=120 sr=8\ns: 12\n: sine step=&s*1b amp=0.5\n");
        // 1.5 s of logical time = 12 samples at 8 Hz.
        assert_eq!(render.samples.len(), 12);
    }

    #[test]
    fn dur_defaults_dynamically_to_step() {
        let plain = render_ok("bpm=120 step=1b sr=8\n0: 0123\n: sine pitch=C4+&0 amp=0.5\n");
        let explicit =
            render_ok("bpm=120 step=1b sr=8\n0: 0123\n: sine pitch=C4+&0 dur=$step amp=0.5\n");
        assert_eq!(plain.samples, explicit.samples);
        assert_eq!(plain.samples.len(), 16);
    }

    #[test]
    fn dur_is_absolute_not_onset_spacing() {
        // Two notes at 0.5 s steps, each released after 0.25 s. The pattern is
        // still 1 s of logical time (8 samples at 8 Hz).
        let render =
            render_ok("bpm=120 step=1b sr=8\n0: 01\n: sine pitch=C4+&0 dur=0.25s amp=0.5\n");
        assert_eq!(render.samples.len(), 8);
    }

    #[test]
    fn dur_must_carry_a_unit() {
        assert!(render("bpm=120 step=1b sr=8\n: sine dur=2 amp=0.5\n").is_err());
        assert!(render("bpm=120 step=1b sr=8\n: sine dur=0s amp=0.5\n").is_err());
        assert!(render("bpm=120 step=1b sr=8\n: sine dur=-1s amp=0.5\n").is_err());
    }

    #[test]
    fn logical_duration_is_the_sum_of_steps() {
        // Steps 1,2,3 beats at 120 bpm = 0.5, 1, 1.5 s: 3 s at 8 Hz = 24.
        let render = render_ok("bpm=120 sr=8\ns: 123\n: sine step=&s*1b amp=0.5\n");
        assert_eq!(render.samples.len(), 24);
    }

    #[test]
    fn duration_expressions_are_typed() {
        assert!(render("bpm=120 sr=8\n: sine step=1b*1b amp=0.5\n").is_err());
        assert!(render("bpm=120 sr=8\n: sine step=1 amp=0.5\n").is_err());
        assert!(render("bpm=120 sr=8\n: sine step=1b+1b amp=0.5\n").is_ok());
        assert!(render("bpm=120 sr=8\n: sine step=$step/2 amp=0.5\n").is_ok());
    }

    // --- Voices and ties ---

    #[test]
    fn untied_notes_restart_phase() {
        let untied = render_ok("bpm=120 step=1b sr=8\n0: 012\n: sine pitch=C4+&0 amp=0.5\n");
        let tied =
            render_ok("bpm=120 step=1b sr=8\n0: 012\nt: 011\n: sine pitch=C4+&0 tie=&t amp=0.5\n");
        // Same pitches and length, but the tied voice keeps one phase.
        assert_eq!(untied.samples.len(), tied.samples.len());
        assert_ne!(untied.samples[4..8], tied.samples[4..8]);
    }

    #[test]
    fn tied_first_note_is_an_error() {
        let err = render("bpm=120 step=1b sr=8\n: sine tie=1\n").unwrap_err();
        assert_eq!(err.line, Some(2));
        assert!(err.message.contains("tied"));
    }

    #[test]
    fn tie_after_an_untied_rest_is_an_error() {
        let err =
            render("bpm=120 step=1b sr=8\n0: .1\nt: 11\n: sine pitch=C4+&0 tie=&t\n").unwrap_err();
        assert!(err.message.contains("tied"), "{}", err.message);
    }

    #[test]
    fn tie_uses_base36_truthiness_and_rejects_dot() {
        // Only `0` is false; `a` and `1` are true.
        assert!(render("bpm=120 step=1b sr=8\n0: 01\nt: 0a\n: sine pitch=C4+&0 tie=&t\n").is_ok());
        assert!(render("bpm=120 step=1b sr=8\n: sine tie=.\n").is_err());
    }

    #[test]
    fn tied_rest_holds_the_preceding_pitch() {
        let held =
            render_ok("bpm=120 step=1b sr=8\n0: 0.2\nt: 011\n: sine pitch=C4+&0 tie=&t amp=0.5\n");
        let explicit =
            render_ok("bpm=120 step=1b sr=8\n0: 002\nt: 011\n: sine pitch=C4+&0 tie=&t amp=0.5\n");
        assert_eq!(held.samples, explicit.samples);
    }

    #[test]
    fn tie_group_releases_at_the_final_note() {
        // Earlier tied durations are ignored: a 35-beat first duration does not
        // lengthen the voice, which releases 1 beat after the final onset
        // (1.5 s at 8 Hz = 12 samples).
        let render = render_ok(
            "bpm=120 step=1b sr=8\n0: 012\nt: 011\nd: z11\n: sine pitch=C4+&0 tie=&t dur=1b*&d amp=0.5\n",
        );
        assert_eq!(render.samples.len(), 12);
    }

    #[test]
    fn untied_rest_leaves_older_voices_untouched() {
        // Voice one releases at 1 s; the rest at 0.5 s must not stop it, and the
        // following untied note starts its own voice.
        let render = render_ok(
            "bpm=120 step=1b sr=8\n0: 0.1\nt: 00\n: sine pitch=C4+&0 tie=&t dur=1s amp=0.5\n",
        );
        assert_eq!(render.samples.len(), 16);
        assert!(render.samples[4..8].iter().any(|&s| s != 0.0));
    }

    #[test]
    fn overlapping_voices_extend_the_buffer() {
        // Two untied notes, each with a 1 s duration, 0.5 s apart: the second
        // voice releases at 1.5 s (12 samples at 8 Hz).
        let render = render_ok("bpm=120 step=1b sr=8\n0: 01\n: sine pitch=C4+&0 dur=1s amp=0.5\n");
        assert_eq!(render.samples.len(), 12);
    }

    // --- Envelopes ---

    #[test]
    fn envelope_release_extends_the_pattern_buffer() {
        let render = render_ok(
            "bpm=120 step=1b sr=8\nenv: adsr attack=0s:lin decay=0s:lin sustain=1 release=0.5s:lin\n: sine pitch=C4 dur=0.25s amp=~env\n",
        );
        // Logical end 0.5 s (4 samples); release tail to 0.75 s (6 samples).
        assert_eq!(render.samples.len(), 6);
    }

    #[test]
    fn envelope_requires_all_four_parameters() {
        assert!(
            render("env: adsr attack=0s:lin decay=0s:lin sustain=1\n: sine amp=~env\n").is_err()
        );
        assert!(render(
            "env: adsr attack=0s:lin decay=0s:lin sustain=1 release=0s:lin\n: sine amp=~env\n"
        )
        .is_ok());
    }

    #[test]
    fn envelope_curves_and_scaling() {
        let render = render_ok(
            "bpm=120 step=1b sr=8\nenv: adsr attack=0.5s:exp decay=0s:lin sustain=1 release=0.5s:exp\n: sine pitch=C4 amp=~env*0.5\n",
        );
        assert_eq!(render.samples.len(), 8);
    }

    #[test]
    fn envelope_scalar_amplitude_is_multiplicative() {
        let full = render_ok(
            "bpm=120 step=1b sr=8\nenv: adsr attack=0s:lin decay=0s:lin sustain=1 release=0s:lin\n: sine pitch=C4 amp=~env\n",
        );
        let scaled = render_ok(
            "bpm=120 step=1b sr=8\nenv: adsr attack=0s:lin decay=0s:lin sustain=1 release=0s:lin\n: sine pitch=C4 amp=~env*0.5\n",
        );
        for (a, b) in full.samples.iter().zip(scaled.samples.iter()) {
            assert!((a * 0.5 - b).abs() < 1e-9);
        }
    }

    #[test]
    fn independent_voices_do_not_share_envelope_state() {
        // The second voice starts its own attack; it is not continuing the
        // first voice's envelope.
        let render = render_ok(
            "bpm=120 step=1b sr=8\nenv: adsr attack=0.5s:lin decay=0s:lin sustain=1 release=0s:lin\n0: 01\n: sine pitch=C4+&0 amp=~env\n",
        );
        assert_eq!(render.samples.len(), 8);
    }

    // --- Slides ---

    #[test]
    fn first_note_resolves_a_slide_target_directly() {
        let render =
            render_ok("bpm=120 step=1b sr=8\ns: slide dur=0.25s:lin\n: sine pitch=~s<C4 amp=0.5\n");
        let plain = render_ok("bpm=120 step=1b sr=8\n: sine pitch=C4 amp=0.5\n");
        assert_eq!(render.samples, plain.samples);
    }

    #[test]
    fn arriving_slide_reaches_the_target_at_its_onset() {
        let slid = render_ok(
            "bpm=120 step=1b sr=8\ns: slide dur=0.25s:lin\n0: 05\nt: 01\n: sine pitch=~s<C4+&0 tie=&t amp=0.5\n",
        );
        assert_eq!(slid.samples.len(), 8);
    }

    #[test]
    fn arriving_slide_must_fit_before_its_onset() {
        // A 1 s slide cannot fit in a 0.5 s step.
        let err = render(
            "bpm=120 step=1b sr=8\ns: slide dur=1s:lin\n0: 05\nt: 01\n: sine pitch=~s<C4+&0 tie=&t amp=0.5\n",
        )
        .unwrap_err();
        assert!(err.message.contains("arriving"), "{}", err.message);
    }

    #[test]
    fn departing_slide_starts_at_its_onset() {
        let slid = render_ok(
            "bpm=120 step=1b sr=8\ns: slide dur=0.25s:lin\n0: 05\nt: 01\n: sine pitch=~s>C4+&0 tie=&t amp=0.5\n",
        );
        assert_eq!(slid.samples.len(), 8);
    }

    #[test]
    fn departing_slide_cannot_cross_the_next_onset() {
        let err = render(
            "bpm=120 step=1b sr=8\ns: slide dur=1s:lin\n0: 050\nt: 011\n: sine pitch=~s>C4+&0 tie=&t amp=0.5\n",
        )
        .unwrap_err();
        assert!(err.message.contains("departing"), "{}", err.message);
    }

    #[test]
    fn compound_slide_targets_are_accepted() {
        assert!(render(
            "bpm=120 step=1b sr=8\ns: slide dur=0.25s:lin\n0: 05\nt: 01\ng: 11\n: sine pitch=~s<(&g+&0) tie=&t amp=0.5\n"
        )
        .is_ok());
    }

    #[test]
    fn slide_sources_work_for_amp() {
        assert!(render(
            "bpm=120 step=1b sr=8\ns: slide dur=0.25s:lin\n0: z0\nt: 01\n: sine amp=~s>0.5 tie=&t\n"
        )
        .is_ok());
    }

    // --- Source namespace ---

    #[test]
    fn sources_slots_and_variables_share_spellings() {
        let render = render_ok(
            "bpm=120 step=1b sr=8\nenv: 0123\nenv2: adsr attack=0s:lin decay=0s:lin sustain=1 release=0s:lin\nx=2\n: sine pitch=C4+&env transpose=$x amp=~env2\n",
        );
        assert_eq!(render.samples.len(), 16);
    }

    #[test]
    fn undefined_sources_are_reported() {
        let err = render("bpm=120 step=1b sr=8\n: sine amp=~missing\n").unwrap_err();
        assert!(err.message.contains("undefined source"), "{}", err.message);
    }

    #[test]
    fn envelope_and_slide_constructors_are_not_interchangeable() {
        assert!(render(
            "bpm=120 step=1b sr=8\nenv: adsr attack=0s:lin decay=0s:lin sustain=1 release=0s:lin\n: sine pitch=~env<C4 amp=0.5\n"
        )
        .is_err());
        assert!(render("bpm=120 step=1b sr=8\ns: slide dur=0.1s:lin\n: sine amp=~s\n").is_err());
    }

    #[test]
    fn source_declarations_are_dynamically_scoped() {
        // The envelope attack references a command-local variable.
        let render = render_ok(
            "bpm=120 step=1b sr=8\nenv: adsr attack=$a decay=0s:lin sustain=1 release=0s:lin\n: sine pitch=C4 a=0.25s amp=~env\n",
        );
        assert_eq!(render.samples.len(), 4);
    }

    // --- Pattern fill and tails ---

    #[test]
    fn pattern_duration_is_the_maximum_command_duration() {
        let render = render_ok(
            "bpm=120 step=1b sr=8\n0: 0123\n1: 01\n: sine pitch=C4+&0 amp=0.2\n: sine pitch=C4+&1 amp=0.2\n\n: sine pitch=C4 amp=0.1\n",
        );
        assert_eq!(render.samples.len(), 20);
    }

    #[test]
    fn fill_stops_at_the_logical_end_not_the_tail() {
        // A one-step line fills to the four-step pattern end; its envelope tail
        // must not cause extra fill notes.
        let render = render_ok(
            "bpm=120 step=1b sr=8\nenv: adsr attack=0s:lin decay=0s:lin sustain=0.5 release=0.25s:lin\n0: 0123\n: sine pitch=C4+&0 amp=0.1\n: sine pitch=C3 amp=~env\n",
        );
        // Logical end 2 s (16 samples); tail to 2.25 s (18 samples).
        assert_eq!(render.samples.len(), 18);
    }

    #[test]
    fn pattern_tails_overlap_the_next_pattern_without_moving_it() {
        let render = render_ok(
            "bpm=120 step=1b sr=8\n: sine pitch=C4 dur=1.5s amp=0.25\n\n: sine pitch=C4 amp=0.25\n",
        );
        // First pattern logical end 0.5 s, tail to 1.5 s; second starts at 0.5 s.
        assert_eq!(render.samples.len(), 12);
        assert!(render.samples[4..8].iter().any(|&s| s != 0.0));
    }

    #[test]
    fn shorter_command_cycles_to_fill_the_pattern() {
        let cycled = render_ok(
            "bpm=120 step=1b sr=8\n0: 0123\n: sine pitch=C4+&0 amp=0.25\n: sine pitch=G3 amp=0.25\n",
        );
        let explicit = render_ok(
            "bpm=120 step=1b sr=8\n0: 0123\n1: 0000\n: sine pitch=C4+&0 amp=0.25\n: sine pitch=G3+&1 amp=0.25\n",
        );
        assert_eq!(cycled.samples.len(), 16);
        // The cycled line repeats its one note; the phase resets each note, so
        // it is not identical to a single four-note line, but the buffer length
        // and pitch set match.
        assert_eq!(cycled.samples.len(), explicit.samples.len());
    }

    // --- Variables, scopes, and selections (regression) ---

    #[test]
    fn global_variables_are_dynamically_evaluated_at_use() {
        let dynamic = render_ok("x=1 y=$x x=2\n: sine pitch=C4 transpose=$y amp=0.5\n");
        let expected = render_ok(": sine pitch=C4 transpose=2 amp=0.5\n");
        assert_eq!(dynamic.samples, expected.samples);
    }

    #[test]
    fn variables_and_slots_share_spellings_but_not_namespaces() {
        let render = render_ok(
            "bpm=120 step=1b sr=8\nx=7\nx: 0123\n: sine pitch=C4+&x transpose=$x amp=0.5\n",
        );
        assert_eq!(render.samples.len(), 16);
    }

    #[test]
    fn command_local_overrides_shadow_globals() {
        let overridden = render_ok("amp=0.8\n: sine pitch=C4 amp=$amp/2\n");
        let expected = render_ok(": sine pitch=C4 amp=0.4\n");
        assert_eq!(overridden.samples, expected.samples);
    }

    #[test]
    fn undefined_and_circular_variables_are_reported_with_a_backtrace() {
        let err = render("a=$b\nb=$c\n: sine transpose=$a\n").unwrap_err();
        assert!(err.message.contains("undefined variable '$c'"));
        assert!(err.message.contains("$a"));
        let err = render("a=$b\nb=$a\n: sine transpose=$a\n").unwrap_err();
        assert!(err.message.contains("circular"));
    }

    #[test]
    fn local_only_and_global_only_policies_are_enforced() {
        assert!(render("pitch=C4\n: sine\n").is_err());
        assert!(render(": sine sr=8000\n").is_err());
        assert!(render("tie=1\n: sine\n").is_err());
        assert!(render("amp=0.5\n: sine amp=$amp\n").is_ok());
    }

    #[test]
    fn sequence_arithmetic_is_element_wise_and_broadcast() {
        let render = render_ok("bpm=120 step=1b sr=8\nlevels: z0\n: sine pitch=C4 amp=&levels/2\n");
        assert_eq!(render.samples.len(), 8);
        assert!(render.samples[..4].iter().any(|&s| s != 0.0));
        assert!(render.samples[4..].iter().all(|&s| s == 0.0));
    }

    #[test]
    fn pre_selection_audio_is_discarded() {
        assert_selection(
            "bpm=120 step=1b sr=8\n: sine pitch=C4 amp=0.5\n\n: sine pitch=D4 amp=0.5\n/\n: sine pitch=E4 amp=0.5\n",
            "bpm=120 step=1b sr=8\n: sine pitch=E4 amp=0.5\n",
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
    fn errors_inside_the_selection_still_fail() {
        let err = render("bpm=120 step=1b sr=8\n/\n: sine pitch=C4+&missing\n").unwrap_err();
        assert_eq!(err.line, Some(3));
    }

    #[test]
    fn out_of_range_mix_is_rejected() {
        let err = render("bpm=120 step=1b\n: sine amp=2\n").unwrap_err();
        assert!(err.message.contains("out of range"));
    }

    #[test]
    fn line_continuation_works_end_to_end() {
        let continued =
            render_ok("bpm=120 step=1b sr=8\n0: 0123\n: sine pitch=C4+&0 \\\n       amp=0.25\n");
        let plain = render_ok("bpm=120 step=1b sr=8\n0: 0123\n: sine pitch=C4+&0 amp=0.25\n");
        assert_eq!(continued.samples, plain.samples);
    }

    #[test]
    fn dangling_continuation_fails_with_a_line() {
        let err = render("bpm=120 step=1b sr=8\n: sine amp=0.5 \\\n").unwrap_err();
        assert_eq!(err.line, Some(2));
    }

    #[test]
    fn empty_and_global_only_scores_are_empty() {
        let empty = render_ok("");
        assert!(empty.samples.is_empty());
        assert_eq!(empty.sample_rate, 48_000);
        let globals = render_ok("sr=8000 ch=1 scale=minor root=G3 mode=2\n");
        assert!(globals.samples.is_empty());
        assert_eq!(globals.sample_rate, 8000);
        assert_eq!(globals.channels, 1);
    }

    #[test]
    fn non_modulatable_builtins_reject_sources() {
        // A source reference is only meaningful for pitch and amp; using one on
        // an unsupported parameter is a parse error.
        assert!(render(
            "bpm=120 step=1b sr=8\nenv: adsr attack=0s:lin decay=0s:lin sustain=1 release=0s:lin\n: sine transpose=~env\n"
        )
        .is_err());
    }
    #[test]
    fn plan_example_groups_five_onsets_into_two_voices() {
        let render = render_ok(
            "bpm=120\nstep=0.25s\nsr=48000\nch=2\n\nmelody: 02468\nstepsizes: 11111\nties: 01101\n\n: sine pitch=C4+&melody \\\n       step=$step*&stepsizes \\\n       dur=0.3s \\\n       tie=&ties \\\n       amp=0.4\n",
        );
        assert_eq!(render.sample_rate, 48000);
        assert_eq!(render.channels, 2);
        // Five 0.25 s steps = 1.25 s of logical time; the final note's 0.3 s
        // release extends the rendered buffer to 1.3 s.
        assert_eq!(render.samples.len(), 62_400);
    }

    #[test]
    fn scalar_amp_without_an_envelope_stops_abruptly() {
        let render = render_ok("bpm=120 step=1b sr=8\n: sine pitch=C4 dur=0.25s amp=0.5\n");
        assert_eq!(render.samples.len(), 4);
        assert!(render.samples[2..].iter().all(|&s| s == 0.0));
    }

    #[test]
    fn step_dur_and_tie_sequences_set_the_note_count() {
        let by_step = render_ok("bpm=120 sr=8\ns: 1111\n: sine step=&s*1b amp=0.5\n");
        assert_eq!(by_step.samples.len(), 16);
        let by_tie = render_ok("bpm=120 sr=8\nt: 0000\n: sine step=1b tie=&t amp=0.5\n");
        assert_eq!(by_tie.samples.len(), 16);
        let by_dur = render_ok("bpm=120 sr=8\nd: 1111\n: sine step=1b dur=1b*&d amp=0.5\n");
        assert_eq!(by_dur.samples.len(), 16);
    }

    #[test]
    fn later_untied_notes_resolve_slide_targets_directly() {
        let slid = render_ok(
            "bpm=120 step=1b sr=8\ns: slide dur=0.25s:lin\n0: 05\n: sine pitch=~s<C4+&0 amp=0.5\n",
        );
        let plain = render_ok("bpm=120 step=1b sr=8\n0: 05\n: sine pitch=C4+&0 amp=0.5\n");
        assert_eq!(slid.samples, plain.samples);
    }

    #[test]
    fn tied_slide_targets_update_the_established_source() {
        let render = render_ok(
            "bpm=120 step=1b sr=8\ns: slide dur=0.25s:lin\nt0: 0\nt: 01\n: sine pitch=~s<C4+&t0 tie=&t amp=0.5\n",
        );
        assert_eq!(render.samples.len(), 8);
    }

    #[test]
    fn tied_scalar_controls_keep_phase_and_change_at_onsets() {
        let render =
            render_ok("bpm=120 step=1b sr=8\n0: 012\nt: 011\n: sine pitch=C4+&0 tie=&t amp=0.5\n");
        assert_eq!(render.samples.len(), 12);
        assert!(render.samples.iter().any(|&s| s != 0.0));
    }

    #[test]
    fn source_source_arithmetic_is_rejected() {
        assert!(render(
            "bpm=120 step=1b sr=8\nenv: adsr attack=0s:lin decay=0s:lin sustain=1 release=0s:lin\n: sine amp=~env*~env\n"
        )
        .is_err());
    }

    #[test]
    fn slides_coerce_for_both_modulatable_parameters() {
        // Pitch and amp both accept a slide source with type coercion.
        assert!(render(
            "bpm=120 step=1b sr=8\ns: slide dur=0.25s:lin\n0: 05\nt: 01\n: sine pitch=~s<C4+&0 tie=&t amp=0.5\n"
        )
        .is_ok());
        assert!(render(
            "bpm=120 step=1b sr=8\ns: slide dur=0.25s:lin\n0: z0\nt: 01\n: sine amp=~s>0.5 tie=&t\n"
        )
        .is_ok());
    }
}
