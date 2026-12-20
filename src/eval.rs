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
use std::sync::Arc;

use crate::builtin;
use crate::dsp::cv::{Follow, Lfo as LfoState, Sh, Slew};
use crate::dsp::filter::{FilterType, Svf};
use crate::dsp::fx::{
    balance, Chorus, Compress, Crush, Delay, DelayType, Distort, DistortType, Eq, Pan, Phaser,
    Ringmod,
};
use crate::dsp::osc::{Osc, OscWave};
use crate::dsp::Frame;
use crate::error::{Error, Result};
use crate::expr::{self, Expr};
use crate::params::{self, SeqKind, SlotSeq, StepExpr, TimedExpr, TimedValue};
use crate::scale::{self, degree_to_midi, Scale};
use crate::score::{
    self, Block, BlockLine, BusBlock, Command, Item, Statement, TapMode, TapSuffix,
};
use crate::signal::{
    Curve, EnvelopeMode, EnvelopeRecipe, LfoRecipe, LfoShape, LfoSync, SlideDir, SlideRecipe,
};
use crate::signal_expr::{self, RawSignalExpr};
use crate::util::{exact_int, is_identifier, scan_identifier};

/// The result of rendering a score.
#[derive(Debug)]
pub struct Render {
    /// Channel-interleaved float samples in `[-1.0, 1.0]`: `ch=1` is mono,
    /// `ch=2` is `[L0, R0, L1, R1, ...]`. Length is `frame_count * channels`.
    pub samples: Vec<f64>,
    pub sample_rate: u32,
    pub channels: u16,
}

// --- Parameter models ---

/// A signal expression with its signal declarations resolved.
#[derive(Debug)]
enum ResolvedSignal {
    Num(f64),
    Slot(String),
    Env(EnvelopeRecipe),
    Lfo(LfoRecipe),
    VoicePitch,
    VoiceAmp,
    /// An intra-block signal tap, reading the mono downmix of `taps[id]`.
    Tap {
        post_bus: bool,
        id: usize,
    },
    Slide {
        recipe: SlideRecipe,
        dir: SlideDir,
        target: Expr,
    },
    Neg(Box<ResolvedSignal>),
    Add(Box<ResolvedSignal>, Box<ResolvedSignal>),
    Sub(Box<ResolvedSignal>, Box<ResolvedSignal>),
    Mul(Box<ResolvedSignal>, Box<ResolvedSignal>),
    Div(Box<ResolvedSignal>, Box<ResolvedSignal>),
}

impl ResolvedSignal {
    /// The distinct slot references contained in this signal, in order.
    fn slots(&self) -> Vec<String> {
        let mut out = Vec::new();
        self.collect_slots(&mut out);
        out
    }

    fn collect_slots(&self, out: &mut Vec<String>) {
        match self {
            ResolvedSignal::Num(_)
            | ResolvedSignal::Env(_)
            | ResolvedSignal::Lfo(_)
            | ResolvedSignal::VoicePitch
            | ResolvedSignal::VoiceAmp
            | ResolvedSignal::Tap { .. } => {}
            ResolvedSignal::Slot(name) => {
                if !out.contains(name) {
                    out.push(name.clone());
                }
            }
            ResolvedSignal::Slide { target, .. } => {
                for name in target.slots() {
                    if !out.contains(&name) {
                        out.push(name);
                    }
                }
            }
            ResolvedSignal::Neg(e) => e.collect_slots(out),
            ResolvedSignal::Add(a, b)
            | ResolvedSignal::Sub(a, b)
            | ResolvedSignal::Mul(a, b)
            | ResolvedSignal::Div(a, b) => {
                a.collect_slots(out);
                b.collect_slots(out);
            }
        }
    }

    /// True when any referenced slot is a rest at `index`.
    fn has_rest_at(&self, index: usize, slot_map: &HashMap<String, SlotSeq>) -> bool {
        self.slots()
            .iter()
            .any(|name| slot_map.get(name).and_then(|seq| seq.at(index)).is_none())
    }

    /// True when the subtree contains no envelope or slide node.
    fn is_pure(&self) -> bool {
        match self {
            ResolvedSignal::Num(_) | ResolvedSignal::Slot(_) => true,
            ResolvedSignal::Env(_)
            | ResolvedSignal::Lfo(_)
            | ResolvedSignal::VoicePitch
            | ResolvedSignal::VoiceAmp
            | ResolvedSignal::Tap { .. }
            | ResolvedSignal::Slide { .. } => false,
            ResolvedSignal::Neg(e) => e.is_pure(),
            ResolvedSignal::Add(a, b)
            | ResolvedSignal::Sub(a, b)
            | ResolvedSignal::Mul(a, b)
            | ResolvedSignal::Div(a, b) => a.is_pure() && b.is_pure(),
        }
    }

    /// The longest active envelope duration in this signal for voice `gate`.
    fn max_env_duration(&self, gate: f64) -> Option<f64> {
        self.max_env_duration_with_amp(gate, None)
    }

    /// The longest active envelope duration in this signal for voice `gate`,
    /// resolving [`ResolvedSignal::VoiceAmp`] to `amp_dur` when present.
    fn max_env_duration_with_amp(&self, gate: f64, amp_dur: Option<f64>) -> Option<f64> {
        let mut max: Option<f64> = None;
        self.collect_env_duration(&mut max, gate, amp_dur);
        max
    }

    fn collect_env_duration(&self, max: &mut Option<f64>, gate: f64, amp_dur: Option<f64>) {
        match self {
            ResolvedSignal::Env(recipe) => {
                let duration = recipe.duration(gate);
                *max = Some(max.map_or(duration, |value| value.max(duration)));
            }
            ResolvedSignal::VoiceAmp => {
                if let Some(duration) = amp_dur {
                    *max = Some(max.map_or(duration, |value| value.max(duration)));
                }
            }
            ResolvedSignal::Num(_)
            | ResolvedSignal::Slot(_)
            | ResolvedSignal::Lfo(_)
            | ResolvedSignal::VoicePitch
            | ResolvedSignal::Tap { .. }
            | ResolvedSignal::Slide { .. } => {}
            ResolvedSignal::Neg(e) => e.collect_env_duration(max, gate, amp_dur),
            ResolvedSignal::Add(a, b)
            | ResolvedSignal::Sub(a, b)
            | ResolvedSignal::Mul(a, b)
            | ResolvedSignal::Div(a, b) => {
                a.collect_env_duration(max, gate, amp_dur);
                b.collect_env_duration(max, gate, amp_dur);
            }
        }
    }

    /// Evaluate a pure scalar/slot subtree for one step; `None` is a rest.
    fn eval_scalar(
        &self,
        index: usize,
        slot_map: &HashMap<String, SlotSeq>,
        line: usize,
    ) -> Result<Option<f64>> {
        match self {
            ResolvedSignal::Num(n) => Ok(Some(*n)),
            ResolvedSignal::Slot(name) => Ok(slot_map.get(name).and_then(|seq| seq.at(index))),
            ResolvedSignal::Neg(e) => Ok(e.eval_scalar(index, slot_map, line)?.map(|v| -v)),
            ResolvedSignal::Add(a, b) => scalar_combine(a, b, index, slot_map, line, |x, y| x + y),
            ResolvedSignal::Sub(a, b) => scalar_combine(a, b, index, slot_map, line, |x, y| x - y),
            ResolvedSignal::Mul(a, b) => scalar_combine(a, b, index, slot_map, line, |x, y| x * y),
            ResolvedSignal::Div(a, b) => {
                match (
                    a.eval_scalar(index, slot_map, line)?,
                    b.eval_scalar(index, slot_map, line)?,
                ) {
                    (Some(x), Some(y)) => {
                        if y == 0.0 {
                            Err(Error::at(line, "division by zero"))
                        } else {
                            Ok(Some(x / y))
                        }
                    }
                    _ => Ok(None),
                }
            }
            ResolvedSignal::Env(_)
            | ResolvedSignal::Lfo(_)
            | ResolvedSignal::VoicePitch
            | ResolvedSignal::VoiceAmp
            | ResolvedSignal::Tap { .. }
            | ResolvedSignal::Slide { .. } => {
                unreachable!("a pure subtree has no envelope, lfo, voice binding, tap, or slide")
            }
        }
    }

    /// Eagerly validate the scalar parts of this signal at `index`.
    ///
    /// Every pure scalar/slot subtree and every slide target is evaluated so
    /// that `1/0`, `1/&zero`, and non-finite results fail during
    /// materialization, even on a rest step or a zero-sample step. A mixed
    /// division such as `~env/0` is caught here too because its right-hand side
    /// is pure.
    fn validate_scalars_at(
        &self,
        index: usize,
        slot_map: &HashMap<String, SlotSeq>,
        line: usize,
    ) -> Result<()> {
        if self.is_pure() {
            if let Some(value) = self.eval_scalar(index, slot_map, line)? {
                if !value.is_finite() {
                    return Err(Error::at(
                        line,
                        "a scalar expression produced a non-finite value",
                    ));
                }
            }
            return Ok(());
        }
        match self {
            ResolvedSignal::Div(a, b) => {
                if b.is_pure() {
                    if let Some(value) = b.eval_scalar(index, slot_map, line)? {
                        if value == 0.0 {
                            return Err(Error::at(line, "division by zero"));
                        }
                    }
                }
                a.validate_scalars_at(index, slot_map, line)?;
                b.validate_scalars_at(index, slot_map, line)?;
            }
            ResolvedSignal::Neg(e) => e.validate_scalars_at(index, slot_map, line)?,
            ResolvedSignal::Add(a, b) | ResolvedSignal::Sub(a, b) | ResolvedSignal::Mul(a, b) => {
                a.validate_scalars_at(index, slot_map, line)?;
                b.validate_scalars_at(index, slot_map, line)?;
            }
            ResolvedSignal::Slide { target, .. } => {
                let resolve = |name: &str| slot_map.get(name).and_then(|seq| seq.at(index));
                if let Some(value) = expr::eval(target, line, &resolve)? {
                    if !value.is_finite() {
                        return Err(Error::at(
                            line,
                            "a slide target produced a non-finite value",
                        ));
                    }
                }
            }
            ResolvedSignal::Env(_)
            | ResolvedSignal::Lfo(_)
            | ResolvedSignal::VoicePitch
            | ResolvedSignal::VoiceAmp
            | ResolvedSignal::Tap { .. }
            | ResolvedSignal::Num(_)
            | ResolvedSignal::Slot(_) => {}
        }
        Ok(())
    }
}

/// Evaluate two pure scalar operands and apply `op` when both are present.
fn scalar_combine<F>(
    a: &ResolvedSignal,
    b: &ResolvedSignal,
    index: usize,
    slot_map: &HashMap<String, SlotSeq>,
    line: usize,
    op: F,
) -> Result<Option<f64>>
where
    F: Fn(f64, f64) -> f64,
{
    match (
        a.eval_scalar(index, slot_map, line)?,
        b.eval_scalar(index, slot_map, line)?,
    ) {
        (Some(x), Some(y)) => Ok(Some(op(x, y))),
        _ => Ok(None),
    }
}

/// A resolved modulatable parameter: a rest or a signal expression.
#[derive(Debug)]
enum SignalParam {
    Rest,
    Expr(ResolvedSignal),
}

impl SignalParam {
    /// The distinct slot references contained in this parameter, in order.
    fn slots(&self) -> Vec<String> {
        match self {
            SignalParam::Rest => Vec::new(),
            SignalParam::Expr(signal) => signal.slots(),
        }
    }

    /// True when the parameter is a rest at `index`.
    fn has_rest_at(&self, index: usize, slot_map: &HashMap<String, SlotSeq>) -> bool {
        match self {
            SignalParam::Rest => true,
            SignalParam::Expr(signal) => signal.has_rest_at(index, slot_map),
        }
    }

    /// The longest active envelope duration in this parameter for voice `gate`.
    fn max_env_duration(&self, gate: f64) -> Option<f64> {
        match self {
            SignalParam::Rest => None,
            SignalParam::Expr(signal) => signal.max_env_duration(gate),
        }
    }
}

/// One command's parsed, slot-resolved recipe.
#[derive(Debug)]
struct CommandRecipe {
    line: usize,
    pitch: SignalParam,
    degree: Option<StepExpr>,
    transpose: SignalParam,
    amp: SignalParam,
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
    root: f64,
    scale_offsets: Vec<u32>,
    bpm: f64,
    sample_rate: f64,
    /// The compiled instrument block, when the command invokes one.
    dsp: Option<Arc<BlockTemplate>>,
    /// Sequence slots referenced by the block's DSP expressions.
    dsp_slots: HashMap<String, SlotSeq>,
    /// `>>@NAME` exclusive primary destination (defaults to `@master`).
    route: Option<String>,
    /// `>@NAME*EXPR` parallel sends with resolved scalar gains.
    sends: Vec<(String, f64)>,
}

/// One materialized note event.
#[derive(Debug)]
struct NoteValues {
    onset_sample: usize,
    onset_seconds: f64,
    dur_seconds: f64,
    tie: bool,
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

/// A compiled per-voice signal: the runtime form of a [`ResolvedSignal`].
#[derive(Debug)]
enum SignalTrack {
    /// A constant value.
    Const(f64),
    /// Piecewise-constant values at `(sample, value)` breakpoints.
    Scalar(Vec<(usize, f64)>),
    /// Interpolating segments; values outside are held.
    Slide(Vec<Segment>),
    /// An envelope.
    Env(EnvelopeRecipe),
    /// A stateless LFO driven by voice or score time.
    Lfo(LfoRecipe),
    /// The current voice's pitch track.
    VoicePitch,
    /// The current voice's amp track.
    VoiceAmp,
    /// An intra-block tap: the mono downmix `0.5 * (L + R)` of `taps[id]`.
    Tap(usize),
    Neg(Box<SignalTrack>),
    Add(Box<SignalTrack>, Box<SignalTrack>),
    Sub(Box<SignalTrack>, Box<SignalTrack>),
    Mul(Box<SignalTrack>, Box<SignalTrack>),
    Div(Box<SignalTrack>, Box<SignalTrack>),
}

/// Per-voice tracks referenced by `$pitch` / `$amp` inside instrument blocks.
#[derive(Clone, Copy)]
struct VoiceRefs<'a> {
    pitch: Option<&'a SignalTrack>,
    transpose: Option<&'a SignalTrack>,
    amp: Option<&'a SignalTrack>,
    gate: f64,
    /// Unison sub-voice pitch offset added to `$pitch`.
    pitch_offset: f64,
}

impl VoiceRefs<'_> {
    fn none() -> VoiceRefs<'static> {
        VoiceRefs {
            pitch: None,
            transpose: None,
            amp: None,
            gate: 0.0,
            pitch_offset: 0.0,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Segment {
    start: usize,
    end: usize,
    from: f64,
    to: f64,
    curve: Curve,
}

impl SignalTrack {
    /// Evaluate the signal at `sample`, checking every division at runtime.
    ///
    /// `elapsed` is seconds since the voice onset; `score_seconds` is seconds
    /// since the start of the selected render, used by `sync=free` LFOs.
    fn eval(
        &self,
        sample: usize,
        elapsed: f64,
        score_seconds: f64,
        refs: &VoiceRefs,
        line: usize,
        taps: &[Frame],
    ) -> Result<f64> {
        Ok(match self {
            SignalTrack::Const(value) => *value,
            SignalTrack::Scalar(points) => scalar_at(points, sample),
            SignalTrack::Slide(segments) => slide_at(segments, sample),
            SignalTrack::Env(recipe) => recipe.value(elapsed, refs.gate),
            SignalTrack::Lfo(recipe) => {
                let base = match recipe.sync {
                    LfoSync::Key => elapsed,
                    LfoSync::Free => score_seconds,
                };
                recipe.value(recipe.phase + base * recipe.freq)
            }
            SignalTrack::Tap(id) => taps
                .get(*id)
                .map(|frame| 0.5 * (frame[0] + frame[1]))
                .unwrap_or(0.0),
            SignalTrack::VoicePitch => {
                let pitch = match refs.pitch {
                    Some(SignalTrack::Const(value)) => *value,
                    Some(track) => track.eval(sample, elapsed, score_seconds, refs, line, taps)?,
                    None => {
                        return Err(Error::at(
                            line,
                            "voice pitch is not available in this context",
                        ))
                    }
                };
                let transpose = match refs.transpose {
                    Some(SignalTrack::Const(value)) => *value,
                    Some(track) => track.eval(sample, elapsed, score_seconds, refs, line, taps)?,
                    None => 0.0,
                };
                pitch + transpose + refs.pitch_offset
            }
            SignalTrack::VoiceAmp => match refs.amp {
                Some(SignalTrack::Const(value)) => *value,
                Some(track) => track.eval(sample, elapsed, score_seconds, refs, line, taps)?,
                None => {
                    return Err(Error::at(
                        line,
                        "voice amp is not available in this context",
                    ))
                }
            },
            SignalTrack::Neg(e) => -e.eval(sample, elapsed, score_seconds, refs, line, taps)?,
            SignalTrack::Add(a, b) => {
                a.eval(sample, elapsed, score_seconds, refs, line, taps)?
                    + b.eval(sample, elapsed, score_seconds, refs, line, taps)?
            }
            SignalTrack::Sub(a, b) => {
                a.eval(sample, elapsed, score_seconds, refs, line, taps)?
                    - b.eval(sample, elapsed, score_seconds, refs, line, taps)?
            }
            SignalTrack::Mul(a, b) => {
                a.eval(sample, elapsed, score_seconds, refs, line, taps)?
                    * b.eval(sample, elapsed, score_seconds, refs, line, taps)?
            }
            SignalTrack::Div(a, b) => {
                let denominator = b.eval(sample, elapsed, score_seconds, refs, line, taps)?;
                if denominator == 0.0 {
                    return Err(Error::at(line, "division by zero"));
                }
                a.eval(sample, elapsed, score_seconds, refs, line, taps)? / denominator
            }
        })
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
    /// The command's source line, used for runtime signal errors.
    line: usize,
    start: usize,
    end: usize,
    /// The gate time relative to the voice start, in seconds.
    gate: f64,
    pitch: SignalTrack,
    transpose: SignalTrack,
    amp: SignalTrack,
    /// Index into the owning pattern's command metadata.
    command: usize,
    /// The instrument block program, when the command is not `: sine`.
    program: Option<VoiceProgram>,
}

/// One committed pattern: all voices that start at the same pattern time.
struct Pattern {
    voices: Vec<Voice>,
    commands: Vec<CommandMeta>,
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

/// A signal declaration: unevaluated constructor text and its source line.
#[derive(Debug, Clone)]
struct SignalDecl {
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
    signals: HashMap<String, SignalDecl>,
    blocks: HashMap<String, Block>,
    /// Score-level `@NAME:` bus definitions, in source order.
    buses: Vec<BusBlock>,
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
    /// Every bus ever sent to by any prepared command or `@bus:` block,
    /// accumulated across selection markers for typo protection.
    ever_sent_buses: std::collections::HashSet<String>,
    /// Every bus ever read by any prepared command or `@bus:` block.
    ever_read_buses: std::collections::HashSet<String>,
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
            &self.dsp_slots,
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

    /// Evaluate the `degree` parameter at `index`; `None` is a rest.
    fn degree_at(&self, index: usize) -> Result<Option<f64>> {
        let Some(degree) = &self.degree else {
            return Ok(None);
        };
        let resolve = |name: &str| self.degree_map.get(name).and_then(|s| s.at(index));
        degree.eval(self.line, &resolve)
    }

    /// True when an untied note at `index` creates no voice.
    fn note_is_rest(&self, index: usize) -> Result<bool> {
        if self.pitch.has_rest_at(index, &self.pitch_map) {
            return Ok(true);
        }
        if self.transpose.has_rest_at(index, &self.transpose_map) {
            return Ok(true);
        }
        if let Some(degree) = &self.degree {
            let resolve = |name: &str| self.degree_map.get(name).and_then(|s| s.at(index));
            if degree.eval(self.line, &resolve)?.is_none() {
                return Ok(true);
            }
        }
        Ok(false)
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
            // Eagerly validate every signal's scalar parts on every step,
            // including rest steps and zero-sample steps.
            if let SignalParam::Expr(signal) = &self.pitch {
                signal.validate_scalars_at(index, &self.pitch_map, line)?;
            }
            if let SignalParam::Expr(signal) = &self.transpose {
                signal.validate_scalars_at(index, &self.transpose_map, line)?;
            }
            if let SignalParam::Expr(signal) = &self.amp {
                signal.validate_scalars_at(index, &self.amp_map, line)?;
            }
            // Pre-bus DSP expressions validate their scalar parts on every
            // step too, so `1/0` inside a filter or oscillator parameter fails
            // deterministically even on a silent step.
            if let Some(dsp) = &self.dsp {
                for signal in &dsp.pre_bus.mods {
                    signal.validate_scalars_at(index, &self.dsp_slots, line)?;
                }
            }
            // Degree expressions are scalar/slot-only; evaluate them here so a
            // division by zero fails even on a step that is otherwise silent.
            self.degree_at(index)?;
            notes.push(NoteValues {
                onset_sample,
                onset_seconds,
                dur_seconds: dur,
                tie: self.tie_at(index)?,
            });
            onset_seconds += step;
        }
        // Post-bus expressions are evaluated once and may not reference slots,
        // envelopes, slides, or voice bindings.
        if let Some(dsp) = &self.dsp {
            for signal in &dsp.post_bus.mods {
                signal.validate_scalars_at(0, &self.dsp_slots, line)?;
            }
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

    /// Resolve materialized notes into independent voices.
    fn build_voices(&self, notes: &[NoteValues], command: usize) -> Result<Vec<Voice>> {
        let mut voices = Vec::new();
        let mut group: Vec<usize> = Vec::new();
        let mut voice_index = 0u64;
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
                    voices.push(self.build_voice(&group, notes, command, voice_index)?);
                    voice_index += 1;
                    group.clear();
                }
                if !self.note_is_rest(index)? {
                    group.push(index);
                }
            }
        }
        if !group.is_empty() {
            voices.push(self.build_voice(&group, notes, command, voice_index)?);
        }
        Ok(voices)
    }

    fn build_voice(
        &self,
        group: &[usize],
        notes: &[NoteValues],
        command: usize,
        voice_index: u64,
    ) -> Result<Voice> {
        let first = &notes[group[0]];
        let last = &notes[*group.last().unwrap()];
        let gate_seconds = last.onset_seconds + last.dur_seconds;
        let gate = gate_seconds - first.onset_seconds;
        let pitch = self.build_pitch_track(group, notes, gate_seconds)?;
        let transpose = self.build_transpose_track(group, notes, gate_seconds)?;
        let amp = self.build_amp_track(group, notes, gate_seconds)?;
        // For `: sine`, voice lifetime follows `amp`'s longest envelope
        // duration. For blocks, voice lifetime follows only envelopes
        // referenced in pre-bus `gain level` expressions (including those
        // arriving via `$amp`); an unused command `amp=~env` does not extend
        // the voice. Gated envelopes report `gate + release`, one-shot
        // envelopes report `attack + hold + decay`, and non-amp envelopes do
        // not extend the voice on their own.
        let env_dur = match &self.dsp {
            None => self.amp.max_env_duration(gate),
            Some(dsp) => {
                let amp_dur = self.amp.max_env_duration(gate);
                let mut max_dur: Option<f64> = None;
                for node in &dsp.pre_bus.nodes {
                    if node.kind == DspKind::Gain {
                        if let Some(index) = node.mod_index(0) {
                            collect_env_duration_with_taps(
                                &dsp.pre_bus.mods[index],
                                gate,
                                amp_dur,
                                &dsp.pre_bus.tap_env_sources,
                                &dsp.pre_bus.mods,
                                &mut max_dur,
                            );
                        }
                    }
                }
                max_dur
            }
        };
        let end_seconds = match env_dur {
            Some(dur) => gate_seconds.max(first.onset_seconds + dur),
            None => gate_seconds,
        };
        let end = to_sample_index(end_seconds * self.sample_rate, self.line)?;
        let program = match &self.dsp {
            Some(template) => {
                Some(self.build_program(template, group, notes, gate_seconds, voice_index)?)
            }
            None => None,
        };
        Ok(Voice {
            line: self.line,
            command,
            program,
            start: first.onset_sample,
            end: end.max(first.onset_sample),
            gate,
            pitch,
            transpose,
            amp,
        })
    }

    /// Instantiate a voice's block program, resolving every modulatable
    /// parameter against the voice's note group.
    fn build_program(
        &self,
        template: &Arc<BlockTemplate>,
        group: &[usize],
        notes: &[NoteValues],
        gate_seconds: f64,
        voice_index: u64,
    ) -> Result<VoiceProgram> {
        let no_rest = |_index: usize| false;
        let mut mods = Vec::with_capacity(template.pre_bus.mods.len());
        for signal in &template.pre_bus.mods {
            mods.push(self.build_track(
                signal,
                group,
                notes,
                gate_seconds,
                &self.dsp_slots,
                &no_rest,
            )?);
        }
        Ok(VoiceProgram {
            template: template.clone(),
            mods,
            voice_index,
        })
    }

    fn build_pitch_track(
        &self,
        group: &[usize],
        notes: &[NoteValues],
        gate_seconds: f64,
    ) -> Result<SignalTrack> {
        if let Some(degree) = &self.degree {
            let mut points = Vec::new();
            for &index in group {
                let resolve = |name: &str| self.degree_map.get(name).and_then(|s| s.at(index));
                if let Some(value) = degree.eval(self.line, &resolve)? {
                    let integer = exact_int(value).ok_or_else(|| {
                        Error::at(
                            self.line,
                            "degree must be an integer within the exactly representable range",
                        )
                    })?;
                    points.push((
                        notes[index].onset_sample,
                        degree_to_midi(&self.scale_offsets, self.root, integer, 0.0),
                    ));
                }
            }
            return Ok(match points.as_slice() {
                [] => SignalTrack::Const(0.0),
                &[(_, value)] => SignalTrack::Const(value),
                _ => SignalTrack::Scalar(points),
            });
        }
        let is_rest = |index: usize| self.pitch.has_rest_at(index, &self.pitch_map);
        match &self.pitch {
            SignalParam::Rest => Ok(SignalTrack::Const(0.0)),
            SignalParam::Expr(signal) => self.build_track(
                signal,
                group,
                notes,
                gate_seconds,
                &self.pitch_map,
                &is_rest,
            ),
        }
    }

    fn build_transpose_track(
        &self,
        group: &[usize],
        notes: &[NoteValues],
        gate_seconds: f64,
    ) -> Result<SignalTrack> {
        let is_rest = |index: usize| self.transpose.has_rest_at(index, &self.transpose_map);
        match &self.transpose {
            SignalParam::Rest => Ok(SignalTrack::Const(0.0)),
            SignalParam::Expr(signal) => self.build_track(
                signal,
                group,
                notes,
                gate_seconds,
                &self.transpose_map,
                &is_rest,
            ),
        }
    }

    fn build_amp_track(
        &self,
        group: &[usize],
        notes: &[NoteValues],
        gate_seconds: f64,
    ) -> Result<SignalTrack> {
        let is_rest = |index: usize| self.amp.has_rest_at(index, &self.amp_map);
        match &self.amp {
            SignalParam::Rest => Ok(SignalTrack::Const(0.0)),
            SignalParam::Expr(signal) => {
                self.build_track(signal, group, notes, gate_seconds, &self.amp_map, &is_rest)
            }
        }
    }

    /// Compile a resolved signal into a per-voice runtime track.
    fn build_track(
        &self,
        signal: &ResolvedSignal,
        group: &[usize],
        notes: &[NoteValues],
        gate_seconds: f64,
        slot_map: &HashMap<String, SlotSeq>,
        is_rest: &dyn Fn(usize) -> bool,
    ) -> Result<SignalTrack> {
        Ok(match signal {
            ResolvedSignal::Num(value) => SignalTrack::Const(*value),
            ResolvedSignal::Slot(name) => {
                let mut points = Vec::new();
                for &index in group {
                    if is_rest(index) {
                        continue;
                    }
                    if let Some(value) = slot_map.get(name).and_then(|seq| seq.at(index)) {
                        points.push((notes[index].onset_sample, value));
                    }
                }
                match points.as_slice() {
                    [] => SignalTrack::Const(0.0),
                    &[(_, value)] => SignalTrack::Const(value),
                    _ => SignalTrack::Scalar(points),
                }
            }
            ResolvedSignal::Env(recipe) => SignalTrack::Env(*recipe),
            ResolvedSignal::Lfo(recipe) => SignalTrack::Lfo(*recipe),
            ResolvedSignal::VoicePitch => SignalTrack::VoicePitch,
            ResolvedSignal::VoiceAmp => SignalTrack::VoiceAmp,
            ResolvedSignal::Tap { id, .. } => SignalTrack::Tap(*id),
            ResolvedSignal::Slide {
                recipe,
                dir,
                target,
            } => {
                let mut targets = Vec::with_capacity(group.len());
                for &index in group {
                    if is_rest(index) {
                        targets.push(None);
                        continue;
                    }
                    let resolve = |name: &str| slot_map.get(name).and_then(|seq| seq.at(index));
                    targets.push(expr::eval(target, self.line, &resolve)?);
                }
                slide_track(
                    group,
                    notes,
                    *dir,
                    *recipe,
                    self.sample_rate,
                    self.line,
                    gate_seconds,
                    &targets,
                )?
            }
            ResolvedSignal::Neg(e) => {
                match self.build_track(e, group, notes, gate_seconds, slot_map, is_rest)? {
                    SignalTrack::Const(v) => SignalTrack::Const(-v),
                    inner => SignalTrack::Neg(Box::new(inner)),
                }
            }
            ResolvedSignal::Add(a, b) => {
                let a = self.build_track(a, group, notes, gate_seconds, slot_map, is_rest)?;
                let b = self.build_track(b, group, notes, gate_seconds, slot_map, is_rest)?;
                match (a, b) {
                    (SignalTrack::Const(x), SignalTrack::Const(y)) => SignalTrack::Const(x + y),
                    (x, SignalTrack::Const(0.0)) => x,
                    (SignalTrack::Const(0.0), y) => y,
                    (a, b) => SignalTrack::Add(Box::new(a), Box::new(b)),
                }
            }
            ResolvedSignal::Sub(a, b) => {
                let a = self.build_track(a, group, notes, gate_seconds, slot_map, is_rest)?;
                let b = self.build_track(b, group, notes, gate_seconds, slot_map, is_rest)?;
                match (a, b) {
                    (SignalTrack::Const(x), SignalTrack::Const(y)) => SignalTrack::Const(x - y),
                    (x, SignalTrack::Const(0.0)) => x,
                    (a, b) => SignalTrack::Sub(Box::new(a), Box::new(b)),
                }
            }
            ResolvedSignal::Mul(a, b) => {
                let a = self.build_track(a, group, notes, gate_seconds, slot_map, is_rest)?;
                let b = self.build_track(b, group, notes, gate_seconds, slot_map, is_rest)?;
                match (a, b) {
                    (SignalTrack::Const(x), SignalTrack::Const(y)) => SignalTrack::Const(x * y),
                    (x, SignalTrack::Const(1.0)) => x,
                    (SignalTrack::Const(1.0), y) => y,
                    (a, b) => SignalTrack::Mul(Box::new(a), Box::new(b)),
                }
            }
            ResolvedSignal::Div(a, b) => {
                let a = self.build_track(a, group, notes, gate_seconds, slot_map, is_rest)?;
                let b = self.build_track(b, group, notes, gate_seconds, slot_map, is_rest)?;
                match (a, b) {
                    (SignalTrack::Const(x), SignalTrack::Const(y)) if y != 0.0 => {
                        SignalTrack::Const(x / y)
                    }
                    (x, SignalTrack::Const(1.0)) => x,
                    (a, b) => SignalTrack::Div(Box::new(a), Box::new(b)),
                }
            }
        })
    }
}

/// Build an interpolating slide track from a tie group.
///
/// `targets[i]` is the slide target for `group[i]`; `None` holds the preceding
/// target (a rest in the containing parameter).
#[allow(clippy::too_many_arguments)]
fn slide_track(
    group: &[usize],
    notes: &[NoteValues],
    dir: SlideDir,
    recipe: SlideRecipe,
    sample_rate: f64,
    line: usize,
    gate_seconds: f64,
    targets: &[Option<f64>],
) -> Result<SignalTrack> {
    if !(recipe.duration.is_finite() && recipe.duration > 0.0) {
        return Err(Error::at(
            line,
            "slide duration must be a finite positive duration",
        ));
    }
    let slide = recipe.duration;
    let mut segments: Vec<Segment> = Vec::new();
    let mut cursor = notes[group[0]].onset_sample;
    let mut current = targets
        .first()
        .copied()
        .flatten()
        .ok_or_else(|| Error::at(line, "a slide needs a target on its first note"))?;

    for (position, &index) in group.iter().enumerate().skip(1) {
        let note = &notes[index];
        let Some(target) = targets[position] else {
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
    // A slide with no segments (for example an untied note whose `dur` rounds
    // to a zero-sample gate while an amp envelope extends the voice) holds its
    // target value instead of falling back to zero.
    if segments.is_empty() {
        Ok(SignalTrack::Const(current))
    } else {
        Ok(SignalTrack::Slide(segments))
    }
}

// --- Instrument block DSP ---

/// Internal variable sentinels bound in a block's base scope so `$pitch` and
/// `$amp` resolve to the command's per-voice pitch and amp tracks.
const SENTINEL_PITCH: &str = "\u{1}p";
const SENTINEL_AMP: &str = "\u{1}a";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DspKind {
    Dup,
    Drop,
    Swap,
    Over,
    Rot,
    Add,
    Sub,
    Mul,
    Mix,
    Gain,
    Osc,
    Filter,
    Distort,
    Crush,
    Phaser,
    Ringmod,
    Compress,
    Eq,
    Pan,
    Delay,
    Chorus,
    /// Stateful block-word LFO: `( -- sig )`.
    Lfo,
    /// Asymmetric slew limiter: `( a -- out )`.
    Slew,
    /// Triggered sample-and-hold: `( in trig -- out )`.
    Sh,
    /// Stereo-linked peak envelope follower: `( a -- env )`.
    Follow,
    /// `( a -- a )`: scale the top frame and accumulate it into a send bus.
    Send {
        target: usize,
        level: usize,
    },
    /// Push `taps[id]` (the full stereo frame) onto the stack.
    ReadTap(usize),
    /// Write the top frame to `taps[id]`, optionally popping it.
    WriteTap {
        id: usize,
        pop: bool,
    },
    /// Evaluate `mods[index]` to a scalar and push `[v, v]`.
    PushSignal(usize),
    /// Push the score-level bus `bus_reads[index]` at the current sample.
    ReadBus(usize),
}

/// One compiled parameter reference.
#[derive(Debug)]
enum ParamRef {
    Scalar(f64),
    Int(i64),
    /// An index into the owning [`DspTemplate::mods`].
    Mod(usize),
    Omitted,
}

/// A compiled stack word with its parameters encoded positionally.
#[derive(Debug)]
struct DspNode {
    kind: DspKind,
    params: Vec<ParamRef>,
    line: usize,
}

impl DspNode {
    fn scalar(&self, index: usize) -> f64 {
        match self.params.get(index) {
            Some(ParamRef::Scalar(value)) => *value,
            Some(ParamRef::Int(value)) => *value as f64,
            _ => 0.0,
        }
    }

    fn int(&self, index: usize) -> i64 {
        match self.params.get(index) {
            Some(ParamRef::Int(value)) => *value,
            Some(ParamRef::Scalar(value)) => *value as i64,
            _ => 0,
        }
    }

    fn mod_index(&self, index: usize) -> Option<usize> {
        match self.params.get(index) {
            Some(ParamRef::Mod(value)) => Some(*value),
            _ => None,
        }
    }
}

/// A block section's nodes plus the unresolved modulatable parameters they
/// reference.
#[derive(Debug, Default)]
struct DspTemplate {
    nodes: Vec<DspNode>,
    mods: Vec<ResolvedSignal>,
    /// Number of stereo tap slots owned by this section.
    tap_count: usize,
    /// `(feedback_slot, source_slot)` pairs copied at the end of each sample.
    feedback_latches: Vec<(usize, usize)>,
    /// Score-level bus names read by `@NAME` lines, indexed by
    /// [`DspKind::ReadBus`].
    bus_reads: Vec<String>,
    /// `send to=@NAME` targets, indexed by [`DspKind::Send`].
    send_targets: Vec<String>,
    /// Compile-time only: pre-bus `mod` indices whose envelopes contributed to
    /// each tap slot, used for voice-lifetime propagation.
    tap_env_sources: Vec<Vec<usize>>,
}

/// Scalar `bus` unison settings.
#[derive(Debug, Clone, Copy)]
struct UnisonParams {
    count: usize,
    detune: f64,
    spread: f64,
    phase: f64,
    transpose: f64,
}

impl Default for UnisonParams {
    fn default() -> Self {
        UnisonParams {
            count: 1,
            detune: 0.0,
            spread: 0.0,
            phase: 0.0,
            transpose: 0.0,
        }
    }
}

/// A fully compiled block: a per-voice pre-bus section and, for a `bus` block,
/// the command-level post-bus section.
#[derive(Debug)]
struct BlockTemplate {
    pre_bus: DspTemplate,
    post_bus: DspTemplate,
    has_bus: bool,
    unison: UnisonParams,
    /// Maximum post-voice tail duration in seconds (default 10 s).
    tail: f64,
}

/// Per-voice algorithm state for one node.
#[derive(Debug)]
enum NodeState {
    None,
    Osc(Box<Osc>),
    Filter(Box<Svf>),
    Distort(Box<Distort>),
    Crush(Box<Crush>),
    Phaser(Box<Phaser>),
    Ringmod(Box<Ringmod>),
    Compress(Box<Compress>),
    Eq(Box<Eq>),
    Delay(Box<Delay>),
    Chorus(Box<Chorus>),
    Lfo(Box<LfoState>),
    Slew(Box<Slew>),
    Sh(Box<Sh>),
    Follow(Box<Follow>),
}

/// One voice's instantiated block program.
#[derive(Debug)]
struct VoiceProgram {
    template: Arc<BlockTemplate>,
    mods: Vec<SignalTrack>,
    voice_index: u64,
}

/// The command-level post-bus section shared by a command's voices.
#[derive(Debug)]
struct CommandMeta {
    line: usize,
    bus: bool,
    template: Option<Arc<BlockTemplate>>,
    post_mods: Vec<SignalTrack>,
    /// `>>@NAME` primary destination (defaults to `@master`).
    route: String,
    /// `>@NAME*EXPR` parallel sends with resolved gains.
    sends: Vec<(String, f64)>,
    /// Sample index where the command's voices and logical time end.
    active_end: usize,
    /// Required consecutive quiet samples before a tail may stop.
    quiet_samples: usize,
    /// Last sample index a tail may reach (`active_end + tail`).
    max_end: usize,
}

fn osc_wave_from_code(code: i64) -> OscWave {
    match code {
        1 => OscWave::Tri,
        2 => OscWave::Saw,
        3 => OscWave::Pulse,
        4 => OscWave::Noise,
        _ => OscWave::Sine,
    }
}

fn filter_type_from_code(code: i64) -> FilterType {
    match code {
        0 => FilterType::Lp12,
        2 => FilterType::Hp12,
        3 => FilterType::Bp12,
        _ => FilterType::Lp24,
    }
}

fn delay_type_from_code(code: i64) -> DelayType {
    match code {
        1 => DelayType::Cross,
        2 => DelayType::PingPong,
        _ => DelayType::Stereo,
    }
}

fn distort_type_from_code(code: i64) -> DistortType {
    match code {
        0 => DistortType::Asym,
        2 => DistortType::Hard,
        _ => DistortType::Soft,
    }
}

fn make_state(
    node: &DspNode,
    sr: f64,
    voice_index: u64,
    unison_index: u64,
    phase_offset: f64,
) -> NodeState {
    match node.kind {
        DspKind::Osc => {
            let wave = osc_wave_from_code(node.int(0));
            let free = node.int(5) != 0;
            let seed = node.int(8);
            let node_index = node.int(10) as u64;
            let initial = if free {
                crate::util::hash_unit(seed, voice_index, unison_index, node_index)
            } else {
                node.scalar(4)
            };
            // Unison sub-voice phase offsets every oscillator in the voice.
            let initial = (initial + phase_offset).rem_euclid(1.0);
            NodeState::Osc(Box::new(Osc::new(
                wave,
                sr,
                initial,
                crate::util::seed64(seed, voice_index, unison_index, node_index),
            )))
        }
        DspKind::Filter => NodeState::Filter(Box::new(Svf::new(sr))),
        DspKind::Distort => NodeState::Distort(Box::new(Distort::new(sr))),
        DspKind::Crush => NodeState::Crush(Box::new(Crush::new(sr))),
        DspKind::Phaser => NodeState::Phaser(Box::new(Phaser::new(sr))),
        DspKind::Ringmod => NodeState::Ringmod(Box::new(Ringmod::new(sr))),
        DspKind::Compress => NodeState::Compress(Box::default()),
        DspKind::Eq => NodeState::Eq(Box::new(Eq::new(sr))),
        DspKind::Delay => NodeState::Delay(Box::new(Delay::new(
            sr,
            [node.scalar(1).max(1.0), node.scalar(2).max(1.0)],
        ))),
        DspKind::Chorus => NodeState::Chorus(Box::new(Chorus::new(sr, node.scalar(1)))),
        DspKind::Lfo => {
            let shape = lfo_shape_from_code(node.int(0));
            let seed = node.int(4);
            let free = node.int(3) != 0;
            let node_index = node.int(5) as u64;
            let initial = if free {
                crate::util::hash_unit(seed, voice_index, unison_index, node_index)
            } else {
                node.scalar(2)
            };
            NodeState::Lfo(Box::new(LfoState::new(shape, sr, seed, initial)))
        }
        DspKind::Slew => NodeState::Slew(Box::new(Slew::new(node.scalar(0), node.scalar(1), sr))),
        DspKind::Sh => NodeState::Sh(Box::default()),
        DspKind::Follow => {
            NodeState::Follow(Box::new(Follow::new(node.scalar(0), node.scalar(1), sr)))
        }
        _ => NodeState::None,
    }
}

fn lfo_shape_from_code(code: i64) -> LfoShape {
    match code {
        1 => LfoShape::Tri,
        2 => LfoShape::Saw,
        3 => LfoShape::Square,
        4 => LfoShape::RandStep,
        5 => LfoShape::RandSmooth,
        _ => LfoShape::Sine,
    }
}

fn lfo_shape_code(shape: LfoShape) -> i64 {
    match shape {
        LfoShape::Sine => 0,
        LfoShape::Tri => 1,
        LfoShape::Saw => 2,
        LfoShape::Square => 3,
        LfoShape::RandStep => 4,
        LfoShape::RandSmooth => 5,
    }
}

/// Context for evaluating one node at one sample.
struct NodeCtx<'a> {
    sample: usize,
    elapsed: f64,
    score_seconds: f64,
    refs: &'a VoiceRefs<'a>,
    sr: f64,
    /// The absolute score sample of this node, used by `@NAME` bus reads.
    score_start: usize,
}

impl NodeCtx<'_> {
    #[inline]
    fn eval_mod(
        &self,
        mods: &[SignalTrack],
        index: usize,
        line: usize,
        taps: &[Frame],
    ) -> Result<f64> {
        let value = match &mods[index] {
            SignalTrack::Const(value) => *value,
            track => track.eval(
                self.sample,
                self.elapsed,
                self.score_seconds,
                self.refs,
                line,
                taps,
            )?,
        };
        if !value.is_finite() {
            return Err(Error::at(
                line,
                "signal expression produced a non-finite value",
            ));
        }
        Ok(value)
    }

    #[inline]
    fn voice_pitch(&self, line: usize, taps: &[Frame]) -> Result<f64> {
        let pitch = match self.refs.pitch {
            Some(SignalTrack::Const(value)) => *value,
            Some(track) => track.eval(
                self.sample,
                self.elapsed,
                self.score_seconds,
                self.refs,
                line,
                taps,
            )?,
            None => return Err(Error::at(line, "filter key tracking needs a voice pitch")),
        };
        let transpose = match self.refs.transpose {
            Some(SignalTrack::Const(value)) => *value,
            Some(track) => track.eval(
                self.sample,
                self.elapsed,
                self.score_seconds,
                self.refs,
                line,
                taps,
            )?,
            None => 0.0,
        };
        Ok(pitch + transpose + self.refs.pitch_offset)
    }
}

fn pop_frame(stack: &mut Vec<Frame>, line: usize) -> Result<Frame> {
    stack
        .pop()
        .ok_or_else(|| Error::at(line, "stack underflow"))
}

/// Apply one compiled node, mutating the sample stack.
#[allow(clippy::too_many_arguments)]
fn apply_node(
    node: &DspNode,
    state: &mut NodeState,
    mods: &[SignalTrack],
    stack: &mut Vec<Frame>,
    ctx: &NodeCtx,
    taps: &mut [Frame],
    sends: &mut [Vec<Frame>],
    bus_reads: &[&[Frame]],
) -> Result<()> {
    let line = node.line;
    match node.kind {
        DspKind::Dup => {
            let top = *stack
                .last()
                .ok_or_else(|| Error::at(line, "stack underflow"))?;
            stack.push(top);
        }
        DspKind::Drop => {
            pop_frame(stack, line)?;
        }
        DspKind::Swap => {
            if stack.len() < 2 {
                return Err(Error::at(line, "stack underflow"));
            }
            let n = stack.len();
            stack.swap(n - 1, n - 2);
        }
        DspKind::Over => {
            if stack.len() < 2 {
                return Err(Error::at(line, "stack underflow"));
            }
            let value = stack[stack.len() - 2];
            stack.push(value);
        }
        DspKind::Rot => {
            if stack.len() < 3 {
                return Err(Error::at(line, "stack underflow"));
            }
            let n = stack.len();
            let a = stack[n - 3];
            stack[n - 3] = stack[n - 2];
            stack[n - 2] = stack[n - 1];
            stack[n - 1] = a;
        }
        DspKind::Add | DspKind::Sub | DspKind::Mul => {
            let b = pop_frame(stack, line)?;
            let a = pop_frame(stack, line)?;
            let out = match node.kind {
                DspKind::Add => [a[0] + b[0], a[1] + b[1]],
                DspKind::Sub => [a[0] - b[0], a[1] - b[1]],
                _ => [a[0] * b[0], a[1] * b[1]],
            };
            stack.push(out);
        }
        DspKind::Mix => {
            let balance = ctx
                .eval_mod(mods, node.mod_index(0).unwrap(), line, &*taps)?
                .clamp(0.0, 1.0);
            let b = pop_frame(stack, line)?;
            let a = pop_frame(stack, line)?;
            stack.push([
                (1.0 - balance) * a[0] + balance * b[0],
                (1.0 - balance) * a[1] + balance * b[1],
            ]);
        }
        DspKind::Gain => {
            let level = ctx.eval_mod(mods, node.mod_index(0).unwrap(), line, &*taps)?;
            let a = pop_frame(stack, line)?;
            stack.push([a[0] * level, a[1] * level]);
        }
        DspKind::Osc => {
            let fm_param = node.mod_index(9);
            let mod_mono = match fm_param {
                Some(_) => {
                    let modulator = pop_frame(stack, line)?;
                    0.5 * (modulator[0] + modulator[1])
                }
                None => 0.0,
            };
            let pitch = ctx.eval_mod(mods, node.mod_index(1).unwrap(), line, &*taps)?;
            let pw = ctx
                .eval_mod(mods, node.mod_index(2).unwrap(), line, &*taps)?
                .clamp(0.01, 0.99);
            let detune = ctx
                .eval_mod(mods, node.mod_index(3).unwrap(), line, &*taps)?
                .max(0.0);
            let fm_index = match fm_param {
                Some(index) => ctx.eval_mod(mods, index, line, &*taps)?,
                None => 0.0,
            };
            let sync = ctx.eval_mod(mods, node.mod_index(6).unwrap(), line, &*taps)? != 0.0;
            let freq = params::midi_to_freq(pitch.clamp(0.0, 127.0));
            let sync_freq = if sync {
                let sync_pitch = ctx.eval_mod(mods, node.mod_index(7).unwrap(), line, &*taps)?;
                params::midi_to_freq(sync_pitch.clamp(0.0, 127.0))
            } else {
                0.0
            };
            let NodeState::Osc(osc) = state else {
                return Err(Error::at(line, "oscillator state mismatch"));
            };
            let value = osc.process(freq, detune, pw, fm_index, mod_mono, sync, sync_freq);
            stack.push([value, value]);
        }
        DspKind::Filter => {
            let cutoff = ctx.eval_mod(mods, node.mod_index(1).unwrap(), line, &*taps)?;
            let q = ctx
                .eval_mod(mods, node.mod_index(2).unwrap(), line, &*taps)?
                .clamp(0.5, 20.0);
            let drive = ctx
                .eval_mod(mods, node.mod_index(3).unwrap(), line, &*taps)?
                .clamp(0.0, 1.0);
            let tracked = if let Some(index) = node.mod_index(4) {
                let track = ctx.eval_mod(mods, index, line, &*taps)?;
                if track != 0.0 {
                    cutoff * 2f64.powf(((ctx.voice_pitch(line, &*taps)? - 60.0) / 12.0) * track)
                } else {
                    cutoff
                }
            } else {
                cutoff
            };
            let fc = tracked.clamp(20.0, 0.45 * ctx.sr);
            let typ = filter_type_from_code(node.int(0));
            let input = pop_frame(stack, line)?;
            let NodeState::Filter(filter) = state else {
                return Err(Error::at(line, "filter state mismatch"));
            };
            stack.push(filter.process(input, fc, q, drive, typ));
        }
        DspKind::Distort => {
            let drive = ctx.eval_mod(mods, node.mod_index(1).unwrap(), line, &*taps)?;
            let cutoff = ctx
                .eval_mod(mods, node.mod_index(2).unwrap(), line, &*taps)?
                .clamp(20.0, 0.45 * ctx.sr);
            let level = ctx
                .eval_mod(mods, node.mod_index(3).unwrap(), line, &*taps)?
                .max(0.0);
            let typ = distort_type_from_code(node.int(0));
            let input = pop_frame(stack, line)?;
            let NodeState::Distort(effect) = state else {
                return Err(Error::at(line, "distort state mismatch"));
            };
            stack.push(effect.process(input, typ, drive, cutoff, level));
        }
        DspKind::Crush => {
            let rate = ctx
                .eval_mod(mods, node.mod_index(0).unwrap(), line, &*taps)?
                .clamp(1.0, ctx.sr);
            let bits = ctx
                .eval_mod(mods, node.mod_index(1).unwrap(), line, &*taps)?
                .clamp(1.0, 24.0);
            let mix = ctx
                .eval_mod(mods, node.mod_index(2).unwrap(), line, &*taps)?
                .clamp(0.0, 1.0);
            let input = pop_frame(stack, line)?;
            let NodeState::Crush(effect) = state else {
                return Err(Error::at(line, "crush state mismatch"));
            };
            stack.push(effect.process(input, rate, bits, mix));
        }
        DspKind::Phaser => {
            let depth = ctx
                .eval_mod(mods, node.mod_index(1).unwrap(), line, &*taps)?
                .clamp(0.0, 1.0);
            let rate = ctx
                .eval_mod(mods, node.mod_index(2).unwrap(), line, &*taps)?
                .max(0.0);
            let feedback = ctx.eval_mod(mods, node.mod_index(3).unwrap(), line, &*taps)?;
            if !(-0.95..=0.95).contains(&feedback) {
                return Err(Error::at(
                    line,
                    "phaser feedback must be within [-0.95, 0.95]",
                ));
            }
            let mix = ctx
                .eval_mod(mods, node.mod_index(4).unwrap(), line, &*taps)?
                .clamp(0.0, 1.0);
            let stages = node.int(0).clamp(1, 6) as usize;
            let input = pop_frame(stack, line)?;
            let NodeState::Phaser(effect) = state else {
                return Err(Error::at(line, "phaser state mismatch"));
            };
            stack.push(effect.process(
                input,
                stages,
                depth,
                rate,
                feedback,
                mix,
                node.scalar(5),
                node.scalar(6),
            ));
        }
        DspKind::Ringmod => {
            let freq = ctx
                .eval_mod(mods, node.mod_index(0).unwrap(), line, &*taps)?
                .max(0.0);
            let mix = ctx
                .eval_mod(mods, node.mod_index(1).unwrap(), line, &*taps)?
                .clamp(0.0, 1.0);
            let input = pop_frame(stack, line)?;
            let NodeState::Ringmod(effect) = state else {
                return Err(Error::at(line, "ringmod state mismatch"));
            };
            stack.push(effect.process(input, freq, mix));
        }
        DspKind::Compress => {
            let threshold = ctx
                .eval_mod(mods, node.mod_index(0).unwrap(), line, &*taps)?
                .min(0.0);
            let ratio = ctx
                .eval_mod(mods, node.mod_index(1).unwrap(), line, &*taps)?
                .max(1.0);
            let level = ctx
                .eval_mod(mods, node.mod_index(4).unwrap(), line, &*taps)?
                .max(0.0);
            let sidechain = match node.mod_index(5) {
                Some(index) => Some(ctx.eval_mod(mods, index, line, &*taps)?),
                None => None,
            };
            let input = pop_frame(stack, line)?;
            let NodeState::Compress(effect) = state else {
                return Err(Error::at(line, "compress state mismatch"));
            };
            stack.push(effect.process(
                input,
                threshold,
                ratio,
                node.scalar(2),
                node.scalar(3),
                level,
                sidechain,
            ));
        }
        DspKind::Eq => {
            let freq = ctx
                .eval_mod(mods, node.mod_index(0).unwrap(), line, &*taps)?
                .clamp(20.0, 0.45 * ctx.sr);
            let gain = ctx
                .eval_mod(mods, node.mod_index(1).unwrap(), line, &*taps)?
                .clamp(-24.0, 24.0);
            let q = ctx
                .eval_mod(mods, node.mod_index(2).unwrap(), line, &*taps)?
                .clamp(0.1, 20.0);
            let tone = ctx
                .eval_mod(mods, node.mod_index(3).unwrap(), line, &*taps)?
                .clamp(-1.0, 1.0);
            let input = pop_frame(stack, line)?;
            let NodeState::Eq(effect) = state else {
                return Err(Error::at(line, "eq state mismatch"));
            };
            stack.push(effect.process(input, freq, gain, q, tone));
        }
        DspKind::Pan => {
            let pos = ctx
                .eval_mod(mods, node.mod_index(0).unwrap(), line, &*taps)?
                .clamp(-1.0, 1.0);
            let input = pop_frame(stack, line)?;
            stack.push(Pan::process(input, pos));
        }
        DspKind::Delay => {
            let feedback = ctx.eval_mod(mods, node.mod_index(3).unwrap(), line, &*taps)?;
            if !(0.0..=0.99).contains(&feedback) {
                return Err(Error::at(line, "delay feedback must be within [0, 0.99]"));
            }
            let tone = ctx
                .eval_mod(mods, node.mod_index(4).unwrap(), line, &*taps)?
                .clamp(-1.0, 1.0);
            let mix = ctx
                .eval_mod(mods, node.mod_index(5).unwrap(), line, &*taps)?
                .clamp(0.0, 1.0);
            let typ = delay_type_from_code(node.int(0));
            let input = pop_frame(stack, line)?;
            let NodeState::Delay(effect) = state else {
                return Err(Error::at(line, "delay state mismatch"));
            };
            stack.push(effect.process(input, typ, feedback, tone, mix));
        }
        DspKind::Chorus => {
            let voices = node.int(0).clamp(1, 4) as usize;
            let depth = ctx
                .eval_mod(mods, node.mod_index(2).unwrap(), line, &*taps)?
                .clamp(0.0, 1.0);
            let rate = ctx
                .eval_mod(mods, node.mod_index(3).unwrap(), line, &*taps)?
                .max(0.0);
            let feedback = ctx.eval_mod(mods, node.mod_index(4).unwrap(), line, &*taps)?;
            if !(-0.95..=0.95).contains(&feedback) {
                return Err(Error::at(
                    line,
                    "chorus feedback must be within [-0.95, 0.95]",
                ));
            }
            let level = ctx
                .eval_mod(mods, node.mod_index(5).unwrap(), line, &*taps)?
                .clamp(0.0, 1.0);
            let input = pop_frame(stack, line)?;
            let NodeState::Chorus(effect) = state else {
                return Err(Error::at(line, "chorus state mismatch"));
            };
            stack.push(effect.process(input, voices, depth, rate, feedback, level));
        }
        DspKind::Lfo => {
            let rate = ctx.eval_mod(mods, node.mod_index(1).unwrap(), line, &*taps)?;
            let NodeState::Lfo(lfo) = state else {
                return Err(Error::at(line, "lfo state mismatch"));
            };
            let value = lfo.process(rate);
            stack.push([value, value]);
        }
        DspKind::Slew => {
            let input = pop_frame(stack, line)?;
            let NodeState::Slew(slew) = state else {
                return Err(Error::at(line, "slew state mismatch"));
            };
            stack.push(slew.process(input));
        }
        DspKind::Sh => {
            let trig = pop_frame(stack, line)?;
            let input = pop_frame(stack, line)?;
            let threshold = ctx.eval_mod(mods, node.mod_index(0).unwrap(), line, &*taps)?;
            let NodeState::Sh(sh) = state else {
                return Err(Error::at(line, "sh state mismatch"));
            };
            stack.push(sh.process(input, trig, threshold));
        }
        DspKind::Follow => {
            let input = pop_frame(stack, line)?;
            let NodeState::Follow(follow) = state else {
                return Err(Error::at(line, "follow state mismatch"));
            };
            stack.push(follow.process(input));
        }
        DspKind::Send { target, level } => {
            let level = ctx.eval_mod(mods, level, line, &*taps)?;
            let top = *stack
                .last()
                .ok_or_else(|| Error::at(line, "stack underflow"))?;
            let buffer = &mut sends[target];
            if let Some(slot) = buffer.get_mut(ctx.sample) {
                slot[0] += top[0] * level;
                slot[1] += top[1] * level;
            }
        }
        DspKind::ReadTap(id) => {
            let frame = taps.get(id).copied().unwrap_or([0.0, 0.0]);
            stack.push(frame);
        }
        DspKind::WriteTap { id, pop } => {
            let top = *stack
                .last()
                .ok_or_else(|| Error::at(line, "stack underflow"))?;
            if let Some(slot) = taps.get_mut(id) {
                *slot = top;
            }
            if pop {
                stack.pop();
            }
        }
        DspKind::PushSignal(index) => {
            let value = ctx.eval_mod(mods, index, line, &*taps)?;
            stack.push([value, value]);
        }
        DspKind::ReadBus(index) => {
            let frame = bus_reads
                .get(index)
                .and_then(|buffer| buffer.get(ctx.score_start + ctx.sample))
                .copied()
                .unwrap_or([0.0, 0.0]);
            stack.push(frame);
        }
    }
    Ok(())
}

/// Execute a node program over `[start, end)` and add the resulting stream into
/// `buffer` (both indexed by pattern-relative sample).
#[allow(clippy::too_many_arguments, clippy::needless_range_loop)]
fn execute_program(
    nodes: &[DspNode],
    states: &mut [NodeState],
    mods: &[SignalTrack],
    refs: &VoiceRefs,
    buffer: &mut [Frame],
    start: usize,
    end: usize,
    score_start: usize,
    sr: f64,
    input: Option<&[Frame]>,
    out_gain: Frame,
    taps: &mut [Frame],
    feedback_latches: &[(usize, usize)],
    bus_reads: &[&[Frame]],
) -> Result<()> {
    let mut stack: Vec<Frame> = Vec::with_capacity(4);
    let mut sends: Vec<Vec<Frame>> = Vec::new();
    for sample in start..end.min(buffer.len()) {
        let elapsed = (sample - start) as f64 / sr;
        let score_seconds = (score_start + sample) as f64 / sr;
        let ctx = NodeCtx {
            sample,
            elapsed,
            score_seconds,
            refs,
            sr,
            score_start,
        };
        stack.clear();
        if let Some(frames) = input {
            stack.push(frames[sample]);
        }
        for (node, state) in nodes.iter().zip(states.iter_mut()) {
            apply_node(
                node, state, mods, &mut stack, &ctx, taps, &mut sends, bus_reads,
            )?;
        }
        for &(fb_id, src_id) in feedback_latches {
            if let Some(src) = taps.get(src_id).copied() {
                if let Some(slot) = taps.get_mut(fb_id) {
                    *slot = src;
                }
            }
        }
        let Some(top) = stack.last() else {
            return Err(Error::at(
                nodes.first().map(|node| node.line).unwrap_or(0),
                "block produced no signal",
            ));
        };
        buffer[sample][0] += top[0] * out_gain[0];
        buffer[sample][1] += top[1] * out_gain[1];
    }
    Ok(())
}

/// Sum of the maximum delay lengths across all delay-bearing post-bus nodes.
fn max_chain_delay_samples(nodes: &[DspNode]) -> usize {
    let mut total = 0usize;
    for node in nodes {
        match node.kind {
            DspKind::Delay => {
                total += node.scalar(1).max(node.scalar(2)).ceil() as usize;
            }
            DspKind::Chorus => {
                total += (node.scalar(1) * 1.45).ceil() as usize;
            }
            _ => {}
        }
    }
    total
}

/// Run a post-bus program, feeding the command bus and silence until the tail
/// goes quiet or `max_end` is reached. Adds into `out` and returns the last
/// sample index that should be kept (at least `active_end`).
#[allow(clippy::too_many_arguments)]
#[allow(clippy::needless_range_loop)]
fn execute_post_bus(
    nodes: &[DspNode],
    states: &mut [NodeState],
    mods: &[SignalTrack],
    refs: &VoiceRefs,
    input: &[Frame],
    out: &mut [Frame],
    active_end: usize,
    max_end: usize,
    quiet_samples: usize,
    score_start: usize,
    sr: f64,
    taps: &mut [Frame],
    feedback_latches: &[(usize, usize)],
    bus_reads: &[&[Frame]],
    sends: &mut [Vec<Frame>],
) -> Result<usize> {
    let end = max_end.min(out.len());
    let mut stack: Vec<Frame> = Vec::with_capacity(4);
    let mut quiet = 0usize;
    let mut last = active_end;
    for sample in 0..end {
        let score_seconds = (score_start + sample) as f64 / sr;
        let ctx = NodeCtx {
            sample,
            elapsed: score_seconds,
            score_seconds,
            refs,
            sr,
            score_start,
        };
        stack.clear();
        stack.push(input.get(sample).copied().unwrap_or([0.0, 0.0]));
        for (node, state) in nodes.iter().zip(states.iter_mut()) {
            apply_node(node, state, mods, &mut stack, &ctx, taps, sends, bus_reads)?;
        }
        for &(fb_id, src_id) in feedback_latches {
            if let Some(src) = taps.get(src_id).copied() {
                if let Some(slot) = taps.get_mut(fb_id) {
                    *slot = src;
                }
            }
        }
        let top = *stack
            .last()
            .ok_or_else(|| Error::at(nodes.first().map(|n| n.line).unwrap_or(0), "empty tail"))?;
        out[sample][0] += top[0];
        out[sample][1] += top[1];
        let main_audible = top[0].abs() > 1e-5 || top[1].abs() > 1e-5;
        let send_audible = sends.iter().any(|buffer| {
            buffer
                .get(sample)
                .is_some_and(|frame| frame[0].abs() > 1e-5 || frame[1].abs() > 1e-5)
        });
        if main_audible {
            last = sample + 1;
        }
        if main_audible || send_audible {
            quiet = 0;
        } else {
            quiet += 1;
        }
        // Use a strict comparison so that a delayed echo landing exactly on the
        // quiet-window boundary is still processed.
        if sample + 1 >= active_end && quiet > quiet_samples {
            break;
        }
    }
    Ok(last.max(active_end))
}

/// Build fresh per-sample algorithm state for a whole node program.
fn make_states(
    nodes: &[DspNode],
    sr: f64,
    voice_index: u64,
    unison_index: u64,
    phase_offset: f64,
) -> Vec<NodeState> {
    nodes
        .iter()
        .map(|node| make_state(node, sr, voice_index, unison_index, phase_offset))
        .collect()
}

fn osc_wave_code(wave: OscWave) -> i64 {
    match wave {
        OscWave::Sine => 0,
        OscWave::Tri => 1,
        OscWave::Saw => 2,
        OscWave::Pulse => 3,
        OscWave::Noise => 4,
    }
}

fn filter_type_code(typ: FilterType) -> i64 {
    match typ {
        FilterType::Lp12 => 0,
        FilterType::Lp24 => 1,
        FilterType::Hp12 => 2,
        FilterType::Bp12 => 3,
    }
}

fn distort_type_code(typ: DistortType) -> i64 {
    match typ {
        DistortType::Asym => 0,
        DistortType::Soft => 1,
        DistortType::Hard => 2,
    }
}

fn delay_type_code(typ: DelayType) -> i64 {
    match typ {
        DelayType::Stereo => 0,
        DelayType::Cross => 1,
        DelayType::PingPong => 2,
    }
}

/// Collect envelope durations reachable through signal taps.
///
/// SSA tap slots are written strictly top-to-bottom, so resolving a tap to the
/// sources stored at its write cannot cycle.
fn collect_env_duration_with_taps(
    signal: &ResolvedSignal,
    gate: f64,
    amp_dur: Option<f64>,
    tap_sources: &[Vec<usize>],
    mods: &[ResolvedSignal],
    max: &mut Option<f64>,
) {
    match signal {
        ResolvedSignal::Env(recipe) => {
            let duration = recipe.duration(gate);
            *max = Some(max.map_or(duration, |value| value.max(duration)));
        }
        ResolvedSignal::VoiceAmp => {
            if let Some(duration) = amp_dur {
                *max = Some(max.map_or(duration, |value| value.max(duration)));
            }
        }
        ResolvedSignal::Tap { id, .. } => {
            if let Some(sources) = tap_sources.get(*id) {
                for &source in sources {
                    if let Some(mod_signal) = mods.get(source) {
                        collect_env_duration_with_taps(
                            mod_signal,
                            gate,
                            amp_dur,
                            tap_sources,
                            mods,
                            max,
                        );
                    }
                }
            }
        }
        ResolvedSignal::Neg(e) => {
            collect_env_duration_with_taps(e, gate, amp_dur, tap_sources, mods, max)
        }
        ResolvedSignal::Add(a, b)
        | ResolvedSignal::Sub(a, b)
        | ResolvedSignal::Mul(a, b)
        | ResolvedSignal::Div(a, b) => {
            collect_env_duration_with_taps(a, gate, amp_dur, tap_sources, mods, max);
            collect_env_duration_with_taps(b, gate, amp_dur, tap_sources, mods, max);
        }
        ResolvedSignal::Num(_)
        | ResolvedSignal::Slot(_)
        | ResolvedSignal::Lfo(_)
        | ResolvedSignal::VoicePitch
        | ResolvedSignal::Slide { .. } => {}
    }
}

/// True when a signal uses syntax that is forbidden in post-bus parameters.
fn uses_post_forbidden(signal: &ResolvedSignal) -> bool {
    match signal {
        ResolvedSignal::Slot(_)
        | ResolvedSignal::Env(_)
        | ResolvedSignal::Slide { .. }
        | ResolvedSignal::VoicePitch
        | ResolvedSignal::VoiceAmp => true,
        ResolvedSignal::Tap { post_bus, .. } => !post_bus,
        ResolvedSignal::Neg(e) => uses_post_forbidden(e),
        ResolvedSignal::Add(a, b)
        | ResolvedSignal::Sub(a, b)
        | ResolvedSignal::Mul(a, b)
        | ResolvedSignal::Div(a, b) => uses_post_forbidden(a) || uses_post_forbidden(b),
        _ => false,
    }
}

/// Collect `NAME=VALUE` parameters into a map, rejecting duplicates and any
/// name outside `allowed`.
fn collect_params<'p>(
    params: &'p [(String, String)],
    allowed: &[&str],
    line: usize,
) -> Result<HashMap<&'p str, &'p str>> {
    let mut map = HashMap::new();
    for (name, value) in params {
        if !allowed.contains(&name.as_str()) {
            return Err(Error::at(line, format!("unknown parameter '{}'", name)));
        }
        if map.insert(name.as_str(), value.as_str()).is_some() {
            return Err(Error::at(line, format!("duplicate parameter '{}'", name)));
        }
    }
    Ok(map)
}

/// Compile a user-defined stack block into a [`BlockTemplate`] against a
/// command's caller scope.
struct BlockCompiler<'a> {
    eval: &'a Evaluator,
    bpm: f64,
    sample_rate: f64,
    tail: f64,
    call_stack: Vec<String>,
    scope: Option<Rc<LocalFrame>>,
    nodes: Vec<DspNode>,
    mods: Vec<ResolvedSignal>,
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
    fn new(
        eval: &'a Evaluator,
        block: &Block,
        command_scope: Option<Rc<LocalFrame>>,
        bpm: f64,
        sample_rate: f64,
    ) -> Self {
        Self::with_mode(eval, block, command_scope, bpm, sample_rate, false)
    }

    /// A `@NAME:` bus block: compiled under post-bus rules, starting at depth 1.
    fn new_bus_block(eval: &'a Evaluator, block: &BusBlock, bpm: f64, sample_rate: f64) -> Self {
        // Reuse the `Block`-shaped constructor by synthesising a header name.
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
            .expand(value, line, self.scope.as_ref(), &mut stack)
    }

    /// Expand a value that must not be a tap or `$pitch`/`$amp` sentinel.
    fn expand_plain(&self, value: &str, line: usize) -> Result<String> {
        let expanded = self.expand(value, line)?;
        self.check_no_sentinels(&expanded, line)?;
        Ok(expanded)
    }

    fn check_no_sentinels(&self, text: &str, line: usize) -> Result<()> {
        if text.contains('\u{1}') {
            return Err(Error::at(
                line,
                "a block signal tap or $pitch/$amp cannot be used where a scalar value is required",
            ));
        }
        Ok(())
    }

    fn scalar(&self, value: &str, line: usize) -> Result<f64> {
        let expanded = self.expand_plain(value, line)?;
        self.eval.parse_scalar(&expanded, line)
    }

    fn integer(&self, value: &str, line: usize) -> Result<i64> {
        let value = self.scalar(value, line)?;
        exact_int(value).ok_or_else(|| Error::at(line, "expected an exact integer"))
    }

    fn duration(&self, value: &str, line: usize) -> Result<f64> {
        let expanded = self.expand_plain(value, line)?;
        params::parse_duration_seconds(&expanded, line, self.bpm)
    }

    /// Resolve a modulatable expression and register it with the current
    /// section, returning its index.
    fn push_signal(&mut self, signal: ResolvedSignal) -> usize {
        self.mods.push(signal);
        self.mods.len() - 1
    }

    /// The default `$pitch` binding for an omitted `osc pitch` / `sync.pitch`.
    fn default_voice_pitch(&self, line: usize) -> Result<ResolvedSignal> {
        if self.in_post {
            Err(Error::at(line, "osc pitch is required after bus"))
        } else {
            Ok(ResolvedSignal::VoicePitch)
        }
    }

    fn mod_signal(&mut self, value: &str, line: usize, allow_notes: bool) -> Result<usize> {
        let expanded = self.expand(value, line)?;
        let raw = signal_expr::parse_signal_expr(&expanded, allow_notes, line)?;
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
        Ok(self.push_signal(signal))
    }

    fn mod_or_default(
        &mut self,
        map: &HashMap<&str, &str>,
        key: &str,
        default: f64,
        line: usize,
        allow_notes: bool,
    ) -> Result<usize> {
        match map.get(key) {
            Some(value) => self.mod_signal(value, line, allow_notes),
            None => Ok(self.push_signal(ResolvedSignal::Num(default))),
        }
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

    fn compile(&mut self, block: &Block) -> Result<()> {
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
        if pop {
            self.apply_effect(1, -1, line, "tap")?;
        } else {
            self.apply_effect(1, 0, line, "tap")?;
        }
        self.push_node(DspKind::WriteTap { id, pop }, vec![], line);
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
            self.push_node(DspKind::ReadTap(id), vec![], line);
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
        let index = self.push_signal(signal);
        self.apply_effect(0, 1, line, "signal push")?;
        self.push_node(DspKind::PushSignal(index), vec![], line);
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
        self.push_node(DspKind::ReadTap(fb_id), vec![], line);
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
        self.push_node(DspKind::ReadBus(index), vec![], line);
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
                self.push_node(DspKind::Dup, vec![], line);
            }
            "drop" => {
                collect_params(params, &[], line)?;
                self.apply_effect(1, -1, line, word)?;
                self.push_node(DspKind::Drop, vec![], line);
            }
            "swap" => {
                collect_params(params, &[], line)?;
                self.apply_effect(2, 0, line, word)?;
                self.push_node(DspKind::Swap, vec![], line);
            }
            "over" => {
                collect_params(params, &[], line)?;
                self.apply_effect(2, 1, line, word)?;
                self.push_node(DspKind::Over, vec![], line);
            }
            "rot" => {
                collect_params(params, &[], line)?;
                self.apply_effect(3, 0, line, word)?;
                self.push_node(DspKind::Rot, vec![], line);
            }
            "add" | "sub" | "mul" => {
                collect_params(params, &[], line)?;
                self.apply_effect(2, -1, line, word)?;
                let kind = match word {
                    "add" => DspKind::Add,
                    "sub" => DspKind::Sub,
                    _ => DspKind::Mul,
                };
                self.push_node(kind, vec![], line);
            }
            "mix" => {
                let map = collect_params(params, &["balance"], line)?;
                self.apply_effect(2, -1, line, word)?;
                let balance = self.mod_or_default(&map, "balance", 0.5, line, false)?;
                self.push_node(DspKind::Mix, vec![ParamRef::Mod(balance)], line);
            }
            "gain" => {
                let map = collect_params(params, &["level"], line)?;
                self.apply_effect(1, 0, line, word)?;
                let level = self.mod_or_default(&map, "level", 1.0, line, false)?;
                self.push_node(DspKind::Gain, vec![ParamRef::Mod(level)], line);
            }
            "osc" => self.compile_osc(params, line)?,
            "filter" => self.compile_filter(params, line)?,
            "distort" => self.compile_distort(params, line)?,
            "crush" => self.compile_crush(params, line)?,
            "phaser" => self.compile_phaser(params, line)?,
            "ringmod" => self.compile_ringmod(params, line)?,
            "compress" => self.compile_compress(params, line)?,
            "eq" => self.compile_eq(params, line)?,
            "pan" => self.compile_pan(params, line)?,
            "delay" => self.compile_delay(params, line)?,
            "chorus" => self.compile_chorus(params, line)?,
            "lfo" => self.compile_lfo(params, line)?,
            "slew" => self.compile_slew(params, line)?,
            "sh" => self.compile_sh(params, line)?,
            "follow" => self.compile_follow(params, line)?,
            "send" => self.compile_send(params, line)?,
            "bus" => self.compile_bus(params, line)?,
            other => return Err(Error::at(line, format!("unknown block word '{}'", other))),
        }
        Ok(())
    }

    fn push_node(&mut self, kind: DspKind, params: Vec<ParamRef>, line: usize) {
        match kind {
            DspKind::Dup => {
                let top = self.env_stack.last().cloned().unwrap_or_default();
                self.env_stack.push(top);
            }
            DspKind::Drop => {
                self.env_stack.pop();
            }
            DspKind::Swap => {
                let n = self.env_stack.len();
                if n >= 2 {
                    self.env_stack.swap(n - 1, n - 2);
                }
            }
            DspKind::Over => {
                let n = self.env_stack.len();
                if n >= 2 {
                    let value = self.env_stack[n - 2].clone();
                    self.env_stack.push(value);
                }
            }
            DspKind::Rot => {
                let n = self.env_stack.len();
                if n >= 3 {
                    let a = self.env_stack.remove(n - 3);
                    self.env_stack.push(a);
                }
            }
            DspKind::Add | DspKind::Sub | DspKind::Mul | DspKind::Mix | DspKind::Sh => {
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
            DspKind::PushSignal(index) => self.env_stack.push(vec![index]),
            DspKind::ReadTap(id) => {
                let value = self.tap_env_sources.get(id).cloned().unwrap_or_default();
                self.env_stack.push(value);
            }
            DspKind::WriteTap { id, pop } => {
                let top = self.env_stack.last().cloned().unwrap_or_default();
                if self.tap_env_sources.len() <= id {
                    self.tap_env_sources.resize(id + 1, Vec::new());
                }
                self.tap_env_sources[id] = top;
                if pop {
                    self.env_stack.pop();
                }
            }
            DspKind::Osc => {
                if params.get(9).is_some_and(|p| matches!(p, ParamRef::Mod(_))) {
                    self.env_stack.pop();
                }
                self.env_stack.push(Vec::new());
            }
            DspKind::Lfo | DspKind::ReadBus(_) => self.env_stack.push(Vec::new()),
            // Unary effects, `gain`, `send`, `slew`, and `follow` preserve the
            // top of the abstract source stack.
            _ => {}
        }
        self.nodes.push(DspNode { kind, params, line });
    }

    fn compile_osc(&mut self, params: &[(String, String)], line: usize) -> Result<()> {
        let map = collect_params(
            params,
            &[
                "wave",
                "pitch",
                "pw",
                "detune",
                "phase",
                "fm",
                "sync",
                "sync.pitch",
                "seed",
            ],
            line,
        )?;
        let has_fm = map.contains_key("fm");
        // `osc` pushes one; with `fm=` it pops the modulator first (net 0).
        self.apply_effect(
            if has_fm { 1 } else { 0 },
            if has_fm { 0 } else { 1 },
            line,
            "osc",
        )?;
        let wave = match map.get("wave") {
            Some(value) => {
                let expanded = self.expand_plain(value, line)?;
                OscWave::parse(&expanded).ok_or_else(|| {
                    Error::at(line, format!("unknown oscillator wave '{}'", expanded))
                })?
            }
            None => OscWave::Sine,
        };
        let pitch = match map.get("pitch") {
            Some(value) => self.mod_signal(value, line, true)?,
            None => {
                let signal = self.default_voice_pitch(line)?;
                self.push_signal(signal)
            }
        };
        let pw = self.mod_or_default(&map, "pw", 0.5, line, false)?;
        let detune = self.mod_or_default(&map, "detune", 0.0, line, false)?;
        let (phase, free) = match map.get("phase") {
            Some(value) => {
                let expanded = self.expand_plain(value, line)?;
                if expanded == "free" {
                    (0.0, 1)
                } else {
                    (self.eval.parse_scalar(&expanded, line)?.rem_euclid(1.0), 0)
                }
            }
            None => (0.0, 0),
        };
        let sync = self.mod_or_default(&map, "sync", 0.0, line, false)?;
        let sync_pitch = match map.get("sync.pitch") {
            Some(value) => self.mod_signal(value, line, true)?,
            None => {
                let signal = self.default_voice_pitch(line)?;
                self.push_signal(signal)
            }
        };
        let seed = match map.get("seed") {
            Some(value) => self.integer(value, line)?,
            None => 0,
        };
        let fm = match map.get("fm") {
            Some(value) => Some(self.mod_signal(value, line, false)?),
            None => None,
        };
        let node_index = self.nodes.len() as i64;
        self.push_node(
            DspKind::Osc,
            vec![
                ParamRef::Int(osc_wave_code(wave)),
                ParamRef::Mod(pitch),
                ParamRef::Mod(pw),
                ParamRef::Mod(detune),
                ParamRef::Scalar(phase),
                ParamRef::Int(free),
                ParamRef::Mod(sync),
                ParamRef::Mod(sync_pitch),
                ParamRef::Int(seed),
                match fm {
                    Some(index) => ParamRef::Mod(index),
                    None => ParamRef::Omitted,
                },
                ParamRef::Int(node_index),
            ],
            line,
        );
        Ok(())
    }

    fn compile_filter(&mut self, params: &[(String, String)], line: usize) -> Result<()> {
        let map = collect_params(params, &["type", "freq", "q", "drive", "track"], line)?;
        self.apply_effect(1, 0, line, "filter")?;
        let typ = match map.get("type") {
            Some(value) => {
                let expanded = self.expand_plain(value, line)?;
                FilterType::parse(&expanded)
                    .ok_or_else(|| Error::at(line, format!("unknown filter type '{}'", expanded)))?
            }
            None => FilterType::Lp24,
        };
        let freq = self.mod_or_default(&map, "freq", 2000.0, line, false)?;
        let q = self.mod_or_default(&map, "q", std::f64::consts::FRAC_1_SQRT_2, line, false)?;
        let drive = self.mod_or_default(&map, "drive", 0.0, line, false)?;
        let track = match map.get("track") {
            Some(value) => {
                if self.in_post {
                    return Err(Error::at(line, "filter track is not allowed after bus"));
                }
                Some(self.mod_signal(value, line, false)?)
            }
            None => None,
        };
        self.push_node(
            DspKind::Filter,
            vec![
                ParamRef::Int(filter_type_code(typ)),
                ParamRef::Mod(freq),
                ParamRef::Mod(q),
                ParamRef::Mod(drive),
                match track {
                    Some(index) => ParamRef::Mod(index),
                    None => ParamRef::Omitted,
                },
            ],
            line,
        );
        Ok(())
    }

    fn compile_distort(&mut self, params: &[(String, String)], line: usize) -> Result<()> {
        let map = collect_params(params, &["type", "drive", "cutoff", "level"], line)?;
        self.apply_effect(1, 0, line, "distort")?;
        let typ = match map.get("type") {
            Some(value) => {
                let expanded = self.expand_plain(value, line)?;
                DistortType::parse(&expanded).ok_or_else(|| {
                    Error::at(line, format!("unknown distortion type '{}'", expanded))
                })?
            }
            None => DistortType::Soft,
        };
        let drive = self.mod_or_default(&map, "drive", 0.0, line, false)?;
        let cutoff = self.mod_or_default(&map, "cutoff", 20000.0, line, false)?;
        let level = self.mod_or_default(&map, "level", 1.0, line, false)?;
        self.push_node(
            DspKind::Distort,
            vec![
                ParamRef::Int(distort_type_code(typ)),
                ParamRef::Mod(drive),
                ParamRef::Mod(cutoff),
                ParamRef::Mod(level),
            ],
            line,
        );
        Ok(())
    }

    fn compile_crush(&mut self, params: &[(String, String)], line: usize) -> Result<()> {
        let map = collect_params(params, &["rate", "bits", "mix"], line)?;
        self.apply_effect(1, 0, line, "crush")?;
        let rate = self.mod_or_default(&map, "rate", self.sample_rate, line, false)?;
        let bits = self.mod_or_default(&map, "bits", 16.0, line, false)?;
        let mix = self.mod_or_default(&map, "mix", 1.0, line, false)?;
        self.push_node(
            DspKind::Crush,
            vec![ParamRef::Mod(rate), ParamRef::Mod(bits), ParamRef::Mod(mix)],
            line,
        );
        Ok(())
    }

    fn compile_phaser(&mut self, params: &[(String, String)], line: usize) -> Result<()> {
        let map = collect_params(
            params,
            &[
                "stages", "depth", "rate", "feedback", "mix", "freq.min", "freq.max",
            ],
            line,
        )?;
        self.apply_effect(1, 0, line, "phaser")?;
        let stages = match map.get("stages") {
            Some(value) => self.integer(value, line)?,
            None => 4,
        };
        if !matches!(stages, 1 | 2 | 4 | 6) {
            return Err(Error::at(line, "phaser stages must be 1, 2, 4, or 6"));
        }
        let depth = self.mod_or_default(&map, "depth", 0.5, line, false)?;
        let rate = self.mod_or_default(&map, "rate", 0.5, line, false)?;
        let feedback = self.mod_or_default(&map, "feedback", 0.0, line, false)?;
        let mix = self.mod_or_default(&map, "mix", 0.5, line, false)?;
        let freq_min = match map.get("freq.min") {
            Some(value) => self.scalar(value, line)?,
            None => 200.0,
        };
        let freq_max = match map.get("freq.max") {
            Some(value) => self.scalar(value, line)?,
            None => 4000.0,
        };
        if !(freq_min.is_finite() && (20.0..=0.45 * self.sample_rate).contains(&freq_min)) {
            return Err(Error::at(line, "phaser freq.min is out of range"));
        }
        if !(freq_max.is_finite() && (freq_min..=0.45 * self.sample_rate).contains(&freq_max)) {
            return Err(Error::at(line, "phaser freq.max is out of range"));
        }
        self.push_node(
            DspKind::Phaser,
            vec![
                ParamRef::Int(stages),
                ParamRef::Mod(depth),
                ParamRef::Mod(rate),
                ParamRef::Mod(feedback),
                ParamRef::Mod(mix),
                ParamRef::Scalar(freq_min),
                ParamRef::Scalar(freq_max),
            ],
            line,
        );
        Ok(())
    }

    fn compile_ringmod(&mut self, params: &[(String, String)], line: usize) -> Result<()> {
        let map = collect_params(params, &["freq", "mix"], line)?;
        self.apply_effect(1, 0, line, "ringmod")?;
        let freq = self.mod_or_default(&map, "freq", 440.0, line, false)?;
        let mix = self.mod_or_default(&map, "mix", 0.5, line, false)?;
        self.push_node(
            DspKind::Ringmod,
            vec![ParamRef::Mod(freq), ParamRef::Mod(mix)],
            line,
        );
        Ok(())
    }

    fn compile_compress(&mut self, params: &[(String, String)], line: usize) -> Result<()> {
        let map = collect_params(
            params,
            &[
                "threshold",
                "ratio",
                "attack",
                "release",
                "level",
                "sidechain",
            ],
            line,
        )?;
        self.apply_effect(1, 0, line, "compress")?;
        let threshold = self.mod_or_default(&map, "threshold", -12.0, line, false)?;
        let ratio = self.mod_or_default(&map, "ratio", 4.0, line, false)?;
        let attack = match map.get("attack") {
            Some(value) => self.duration(value, line)?,
            None => 0.01,
        };
        let release = match map.get("release") {
            Some(value) => self.duration(value, line)?,
            None => 0.1,
        };
        if attack < 0.0 || release < 0.0 {
            return Err(Error::at(
                line,
                "compressor attack and release must be non-negative",
            ));
        }
        let attack_coeff = if attack == 0.0 {
            0.0
        } else {
            (-1.0 / (attack * self.sample_rate)).exp()
        };
        let release_coeff = if release == 0.0 {
            0.0
        } else {
            (-1.0 / (release * self.sample_rate)).exp()
        };
        let level = self.mod_or_default(&map, "level", 1.0, line, false)?;
        let sidechain = match map.get("sidechain") {
            Some(value) => Some(self.mod_signal(value, line, false)?),
            None => None,
        };
        self.push_node(
            DspKind::Compress,
            vec![
                ParamRef::Mod(threshold),
                ParamRef::Mod(ratio),
                ParamRef::Scalar(attack_coeff),
                ParamRef::Scalar(release_coeff),
                ParamRef::Mod(level),
                match sidechain {
                    Some(index) => ParamRef::Mod(index),
                    None => ParamRef::Omitted,
                },
            ],
            line,
        );
        Ok(())
    }

    fn compile_eq(&mut self, params: &[(String, String)], line: usize) -> Result<()> {
        let map = collect_params(params, &["freq", "gain", "q", "tone"], line)?;
        self.apply_effect(1, 0, line, "eq")?;
        let freq = self.mod_or_default(&map, "freq", 1000.0, line, false)?;
        let gain = self.mod_or_default(&map, "gain", 0.0, line, false)?;
        let q = self.mod_or_default(&map, "q", 1.0, line, false)?;
        let tone = self.mod_or_default(&map, "tone", 0.0, line, false)?;
        self.push_node(
            DspKind::Eq,
            vec![
                ParamRef::Mod(freq),
                ParamRef::Mod(gain),
                ParamRef::Mod(q),
                ParamRef::Mod(tone),
            ],
            line,
        );
        Ok(())
    }

    fn compile_pan(&mut self, params: &[(String, String)], line: usize) -> Result<()> {
        let map = collect_params(params, &["pos"], line)?;
        self.apply_effect(1, 0, line, "pan")?;
        let pos = self.mod_or_default(&map, "pos", 0.0, line, false)?;
        self.push_node(DspKind::Pan, vec![ParamRef::Mod(pos)], line);
        Ok(())
    }

    fn compile_delay(&mut self, params: &[(String, String)], line: usize) -> Result<()> {
        let map = collect_params(
            params,
            &["type", "time", "spread", "feedback", "tone", "mix"],
            line,
        )?;
        self.apply_effect(1, 0, line, "delay")?;
        let typ = match map.get("type") {
            Some(value) => {
                let expanded = self.expand_plain(value, line)?;
                DelayType::parse(&expanded)
                    .ok_or_else(|| Error::at(line, format!("unknown delay type '{}'", expanded)))?
            }
            None => DelayType::Stereo,
        };
        // Default base time is a half beat.
        let time = match map.get("time") {
            Some(value) => self.duration(value, line)?,
            None => 0.5 * 60.0 / self.bpm,
        };
        if !(time.is_finite() && (0.0001..=10.0).contains(&time)) {
            return Err(Error::at(line, "delay time must be within [0.1ms, 10s]"));
        }
        let spread = match map.get("spread") {
            Some(value) => self.duration(value, line)?,
            None => 0.0,
        };
        if !(spread.is_finite() && spread.abs() <= 5.0) {
            return Err(Error::at(line, "delay spread must be within ±5s"));
        }
        let (len_l, len_r) = if spread > 0.0 {
            (time, time + spread)
        } else {
            (time + spread.abs(), time)
        };
        let feedback = self.mod_or_default(&map, "feedback", 0.0, line, false)?;
        let tone = self.mod_or_default(&map, "tone", 0.0, line, false)?;
        let mix = self.mod_or_default(&map, "mix", 0.0, line, false)?;
        self.push_node(
            DspKind::Delay,
            vec![
                ParamRef::Int(delay_type_code(typ)),
                ParamRef::Scalar(len_l * self.sample_rate),
                ParamRef::Scalar(len_r * self.sample_rate),
                ParamRef::Mod(feedback),
                ParamRef::Mod(tone),
                ParamRef::Mod(mix),
            ],
            line,
        );
        Ok(())
    }

    fn compile_chorus(&mut self, params: &[(String, String)], line: usize) -> Result<()> {
        let map = collect_params(
            params,
            &["voices", "delay", "depth", "rate", "feedback", "level"],
            line,
        )?;
        self.apply_effect(1, 0, line, "chorus")?;
        let voices = match map.get("voices") {
            Some(value) => self.integer(value, line)?,
            None => 2,
        };
        if !(1..=4).contains(&voices) {
            return Err(Error::at(line, "chorus voices must be within [1, 4]"));
        }
        let delay = match map.get("delay") {
            Some(value) => self.duration(value, line)?,
            None => 0.01,
        };
        if !(delay.is_finite() && (0.0001..=0.05).contains(&delay)) {
            return Err(Error::at(line, "chorus delay must be within [0.1ms, 50ms]"));
        }
        let depth = self.mod_or_default(&map, "depth", 0.0, line, false)?;
        let rate = self.mod_or_default(&map, "rate", 0.5, line, false)?;
        let feedback = self.mod_or_default(&map, "feedback", 0.0, line, false)?;
        let level = self.mod_or_default(&map, "level", 0.0, line, false)?;
        self.push_node(
            DspKind::Chorus,
            vec![
                ParamRef::Int(voices),
                ParamRef::Scalar(delay * self.sample_rate),
                ParamRef::Mod(depth),
                ParamRef::Mod(rate),
                ParamRef::Mod(feedback),
                ParamRef::Mod(level),
            ],
            line,
        );
        Ok(())
    }

    fn compile_lfo(&mut self, params: &[(String, String)], line: usize) -> Result<()> {
        let map = collect_params(params, &["shape", "rate", "phase", "seed"], line)?;
        self.apply_effect(0, 1, line, "lfo")?;
        let shape = match map.get("shape") {
            Some(value) => {
                let expanded = self.expand_plain(value, line)?;
                LfoShape::parse(&expanded, line)?
            }
            None => LfoShape::Sine,
        };
        let rate = self.mod_or_default(&map, "rate", 1.0, line, false)?;
        let (phase, free) = match map.get("phase") {
            Some(value) => {
                let expanded = self.expand_plain(value, line)?;
                if expanded == "free" {
                    (0.0, 1)
                } else {
                    let value = self.eval.parse_scalar(&expanded, line)?;
                    if !value.is_finite() {
                        return Err(Error::at(line, "lfo phase must be a finite number"));
                    }
                    (crate::util::wrap_unit(value), 0)
                }
            }
            None => (0.0, 0),
        };
        let seed = match map.get("seed") {
            Some(value) => self.integer(value, line)?,
            None => 0,
        };
        let node_index = self.nodes.len() as i64;
        self.push_node(
            DspKind::Lfo,
            vec![
                ParamRef::Int(lfo_shape_code(shape)),
                ParamRef::Mod(rate),
                ParamRef::Scalar(phase),
                ParamRef::Int(free),
                ParamRef::Int(seed),
                ParamRef::Int(node_index),
            ],
            line,
        );
        Ok(())
    }

    fn compile_slew(&mut self, params: &[(String, String)], line: usize) -> Result<()> {
        let map = collect_params(params, &["rise", "fall"], line)?;
        self.apply_effect(1, 0, line, "slew")?;
        let rise = match map.get("rise") {
            Some(value) => self.duration(value, line)?,
            None => 0.0,
        };
        let fall = match map.get("fall") {
            Some(value) => self.duration(value, line)?,
            None => rise,
        };
        if !(rise.is_finite() && rise >= 0.0) {
            return Err(Error::at(line, "slew rise must be a non-negative duration"));
        }
        if !(fall.is_finite() && fall >= 0.0) {
            return Err(Error::at(line, "slew fall must be a non-negative duration"));
        }
        self.push_node(
            DspKind::Slew,
            vec![ParamRef::Scalar(rise), ParamRef::Scalar(fall)],
            line,
        );
        Ok(())
    }

    fn compile_sh(&mut self, params: &[(String, String)], line: usize) -> Result<()> {
        let map = collect_params(params, &["threshold"], line)?;
        self.apply_effect(2, -1, line, "sh")?;
        let threshold = self.mod_or_default(&map, "threshold", 0.0, line, false)?;
        self.push_node(DspKind::Sh, vec![ParamRef::Mod(threshold)], line);
        Ok(())
    }

    fn compile_follow(&mut self, params: &[(String, String)], line: usize) -> Result<()> {
        let map = collect_params(params, &["attack", "release"], line)?;
        self.apply_effect(1, 0, line, "follow")?;
        let attack = match map.get("attack") {
            Some(value) => self.duration(value, line)?,
            None => 0.005,
        };
        let release = match map.get("release") {
            Some(value) => self.duration(value, line)?,
            None => 0.1,
        };
        if !(attack.is_finite() && attack >= 0.0) {
            return Err(Error::at(
                line,
                "follow attack must be a non-negative duration",
            ));
        }
        if !(release.is_finite() && release >= 0.0) {
            return Err(Error::at(
                line,
                "follow release must be a non-negative duration",
            ));
        }
        self.push_node(
            DspKind::Follow,
            vec![ParamRef::Scalar(attack), ParamRef::Scalar(release)],
            line,
        );
        Ok(())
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
        let level = self.mod_or_default(&map, "level", 1.0, line, false)?;
        self.push_node(DspKind::Send { target, level }, vec![], line);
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
        self.tap_env_sources.resize(self.tap_count, Vec::new());
        self.pre = DspTemplate {
            nodes: std::mem::take(&mut self.nodes),
            mods: std::mem::take(&mut self.mods),
            tap_count: self.tap_count,
            feedback_latches: std::mem::take(&mut self.feedback_latches),
            bus_reads: std::mem::take(&mut self.bus_reads),
            send_targets: std::mem::take(&mut self.send_targets),
            tap_env_sources: std::mem::take(&mut self.tap_env_sources),
        };
        self.tap_count = 0;
        self.last_write.clear();
        self.env_stack.clear();
        self.has_bus = true;
        self.in_post = true;
        self.depth = 1;
        Ok(())
    }

    fn finish(mut self) -> Result<BlockTemplate> {
        self.finish_scope()?;
        self.tap_env_sources.resize(self.tap_count, Vec::new());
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
            let post_bus = DspTemplate {
                nodes: std::mem::take(&mut self.nodes),
                mods: std::mem::take(&mut self.mods),
                tap_count: self.tap_count,
                feedback_latches: std::mem::take(&mut self.feedback_latches),
                bus_reads: std::mem::take(&mut self.bus_reads),
                send_targets: std::mem::take(&mut self.send_targets),
                tap_env_sources: std::mem::take(&mut self.tap_env_sources),
            };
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
            Ok(BlockTemplate {
                pre_bus: DspTemplate {
                    nodes: std::mem::take(&mut self.nodes),
                    mods: std::mem::take(&mut self.mods),
                    tap_count: self.tap_count,
                    feedback_latches: std::mem::take(&mut self.feedback_latches),
                    bus_reads: std::mem::take(&mut self.bus_reads),
                    send_targets: std::mem::take(&mut self.send_targets),
                    tap_env_sources: std::mem::take(&mut self.tap_env_sources),
                },
                post_bus: DspTemplate::default(),
                has_bus: false,
                unison: UnisonParams::default(),
                tail: self.tail,
            })
        }
    }
}

/// True when a block body invokes `bus`.
fn block_contains_bus(block: &Block) -> bool {
    block
        .body
        .iter()
        .any(|line| matches!(line, BlockLine::Word { word, .. } if word == "bus"))
}

impl Evaluator {
    fn new() -> Self {
        Evaluator {
            slots: HashMap::new(),
            signals: HashMap::new(),
            blocks: HashMap::new(),
            buses: Vec::new(),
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
            ever_sent_buses: std::collections::HashSet::new(),
            ever_read_buses: std::collections::HashSet::new(),
        }
    }

    /// Record the buses a prepared command sends to and reads.
    fn record_command_buses(&mut self, recipe: &CommandRecipe) {
        if let Some(route) = &recipe.route {
            self.ever_sent_buses.insert(route.clone());
        }
        for (target, _) in &recipe.sends {
            self.ever_sent_buses.insert(target.clone());
        }
        if let Some(template) = &recipe.dsp {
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
                self.seen_music = true;
                self.pattern_open = true;
                let prepared = self.prepare_command(command)?;
                self.record_command_buses(&prepared.recipe);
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
        let mut metas: Vec<CommandMeta> = Vec::new();
        let mut rendered_len = 0usize;

        for command in &mut commands {
            if command.values.logical_duration < pattern_logical {
                command.values = command.recipe.fill(pattern_logical)?;
            }
            let command_index = metas.len();
            let (bus, template, post_mods) = match &command.recipe.dsp {
                Some(t) => {
                    let post_mods = if t.has_bus {
                        let no_rest = |_index: usize| false;
                        let mut mods = Vec::with_capacity(t.post_bus.mods.len());
                        for signal in &t.post_bus.mods {
                            mods.push(command.recipe.build_track(
                                signal,
                                &[],
                                &[],
                                0.0,
                                &command.recipe.dsp_slots,
                                &no_rest,
                            )?);
                        }
                        mods
                    } else {
                        Vec::new()
                    };
                    (t.has_bus, Some(t.clone()), post_mods)
                }
                None => (false, None, Vec::new()),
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
                let nodes = &command.recipe.dsp.as_ref().unwrap().post_bus.nodes;
                let max_chain = max_chain_delay_samples(nodes);
                // One extra sample covers a delay line whose first echo lands
                // exactly `max_chain` samples after the last audible input.
                let quiet = ((0.1 * sr).round() as usize).max(max_chain) + 1;
                let tail_samples = match &command.recipe.dsp {
                    Some(t) => (t.tail * sr).round() as usize,
                    None => 0,
                };
                (quiet, active_end + tail_samples)
            } else {
                (0, active_end)
            };
            metas.push(CommandMeta {
                line: command.recipe.line,
                bus,
                template,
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

    /// Reject bus references that are neither defined nor paired with a
    /// complementary send/read anywhere in the score.
    fn validate_buses(&self, bus_templates: &[BlockTemplate]) -> Result<()> {
        let defined: std::collections::HashSet<&str> =
            self.buses.iter().map(|bus| bus.name.as_str()).collect();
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
                if let Some(t) = &meta.template {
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
            // Braced forms `${name}` and `${name=default}` delimit the
            // identifier and allow a lazily evaluated default.
            if bytes.get(pos + 1) == Some(&b'{') {
                let (inner, next) = braced_span(source, pos, use_line, stack)?;
                let (name, default) = match inner.find('=') {
                    Some(equals) => (&inner[..equals], Some(&inner[equals + 1..])),
                    None => (inner, None),
                };
                if !is_identifier(name) {
                    return Err(trace_error(
                        use_line,
                        format!("invalid variable name '{}' in '${{...}}'", name),
                        stack,
                    ));
                }
                if default == Some("") {
                    return Err(trace_error(
                        use_line,
                        format!("empty default in '${{{}=...}}'", name),
                        stack,
                    ));
                }
                match default {
                    Some(default)
                        if self.lookup_var(name, locals).is_none()
                            && builtin::default_source(name).is_none() =>
                    {
                        let expanded = self.expand(default, use_line, locals, stack)?;
                        out.push_str(&expanded);
                    }
                    _ => out.push_str(&self.expand_name(name, use_line, locals, stack)?),
                }
                pos = next;
                continue;
            }
            let start = pos + 1;
            let end = scan_identifier(bytes, start).ok_or_else(|| {
                trace_error(use_line, "expected a variable name after '$'", stack)
            })?;
            let name = &source[start..end];
            out.push_str(&self.expand_name(name, use_line, locals, stack)?);
            pos = end;
        }
        Ok(out)
    }

    /// Expand one variable reference from the current scope chain.
    ///
    /// An unbound builtin name expands to its declared default, so a
    /// command-local override such as `step=$step*&s` sees the inherited value.
    /// Unbound names without a default are compile errors.
    fn expand_name(
        &self,
        name: &str,
        use_line: usize,
        locals: Option<&Rc<LocalFrame>>,
        stack: &mut Vec<VarFrame>,
    ) -> Result<String> {
        let Some(found) = self.lookup_var(name, locals) else {
            if let Some(default) = builtin::default_source(name) {
                return Ok(default.to_string());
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
        let expanded = self.expand(&found.source, found.line, found.captured.as_ref(), stack)?;
        stack.pop();
        Ok(expanded)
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

        let mut sends: Vec<(String, f64)> = Vec::new();
        for (target, gain) in &command.sends {
            if sends.iter().any(|(name, _)| name == target) {
                return Err(Error::at(line, format!("duplicate send to '@{}'", target)));
            }
            let gain = match gain {
                Some(expr) => {
                    let mut stack = Vec::new();
                    let expanded = self.expand(expr, line, scope, &mut stack)?;
                    let value = self.parse_scalar(&expanded, line)?;
                    if !value.is_finite() {
                        return Err(Error::at(line, "send gain must be finite"));
                    }
                    value
                }
                None => 1.0,
            };
            sends.push((target.clone(), gain));
        }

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
                self.parse_signal_param(&source, source_line, scope, bpm, "pitch")?
            }
            None => SignalParam::Expr(ResolvedSignal::Num(69.0)),
        };
        let degree = match degree_source {
            Some((source, source_line)) => Some(params::parse_step_expr(&source, source_line)?),
            None => None,
        };

        let (transpose_source, transpose_line) =
            self.source_or_default("transpose", scope, line)?;
        let transpose =
            self.parse_signal_param(&transpose_source, transpose_line, scope, bpm, "transpose")?;

        let (amp_source, amp_line) = self.source_or_default("amp", scope, line)?;
        let amp = self.parse_signal_param(&amp_source, amp_line, scope, bpm, "amp")?;

        let tie = match self.binding_source("tie", scope)? {
            Some((source, source_line)) => params::parse_tie_expr(&source, source_line)?,
            None => StepExpr::Expr(Expr::Num(0.0)),
        };

        let pitch_refs = pitch.slots();
        let amp_refs = amp.slots();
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

        let scale_offsets = scale.mode_offsets(mode);

        let mut recipe = CommandRecipe {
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
            scale_offsets,
            bpm,
            sample_rate: sample_rate as f64,
            dsp: None,
            dsp_slots: HashMap::new(),
            route: command.route.clone(),
            sends,
        };
        if command.name != "sine" {
            let block = self.blocks.get(&command.name).ok_or_else(|| {
                Error::at(command.line, format!("unknown command '{}'", command.name))
            })?;
            let mut compiler =
                BlockCompiler::new(self, block, locals.clone(), bpm, sample_rate as f64);
            compiler.compile(block)?;
            let template = compiler.finish()?;
            let mut refs: Vec<String> = Vec::new();
            for signal in template
                .pre_bus
                .mods
                .iter()
                .chain(template.post_bus.mods.iter())
            {
                for name in signal.slots() {
                    if !refs.contains(&name) {
                        refs.push(name);
                    }
                }
            }
            recipe.dsp_slots =
                self.resolve_slots(&command.prefix, &refs, SeqKind::Numeric, line)?;
            recipe.dsp = Some(Arc::new(template));
        }
        let values = recipe.materialize(recipe.note_count())?;
        Ok(PreparedCommand { recipe, values })
    }

    /// Parse a modulatable parameter value into a [`SignalParam`].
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
        let raw = signal_expr::parse_signal_expr(source, name == "pitch", source_line)?;
        Ok(SignalParam::Expr(self.resolve_signal(
            &raw,
            scope,
            source_line,
            bpm,
        )?))
    }

    /// Resolve the `~` references in a raw signal expression in the current scope.
    fn resolve_signal(
        &self,
        raw: &RawSignalExpr,
        scope: Option<&Rc<LocalFrame>>,
        line: usize,
        bpm: f64,
    ) -> Result<ResolvedSignal> {
        Ok(match raw {
            RawSignalExpr::Num(value) => ResolvedSignal::Num(*value),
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

    /// Resolve `~name` to an envelope or LFO, expanding the declaration in scope.
    fn resolve_named_signal(
        &self,
        name: &str,
        scope: Option<&Rc<LocalFrame>>,
        line: usize,
        bpm: f64,
    ) -> Result<ResolvedSignal> {
        let decl = self.signal_decl(name, line)?;
        let mut stack = Vec::new();
        let expanded = self.expand(&decl.value, decl.line, scope, &mut stack)?;
        reject_sentinels(&expanded, decl.line)?;
        let mut tokens = expanded.split_whitespace();
        let constructor = tokens
            .next()
            .ok_or_else(|| Error::at(decl.line, "empty signal declaration"))?;
        match constructor {
            "env" | "adsr" => Ok(ResolvedSignal::Env(self.parse_env(tokens, decl.line, bpm)?)),
            "lfo" => Ok(ResolvedSignal::Lfo(self.parse_lfo(tokens, decl.line, bpm)?)),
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

    /// Resolve `~name<target` to a slide recipe.
    fn resolve_slide(
        &self,
        name: &str,
        scope: Option<&Rc<LocalFrame>>,
        line: usize,
        bpm: f64,
    ) -> Result<SlideRecipe> {
        let decl = self.signal_decl(name, line)?;
        let mut stack = Vec::new();
        let expanded = self.expand(&decl.value, decl.line, scope, &mut stack)?;
        reject_sentinels(&expanded, decl.line)?;
        let mut tokens = expanded.split_whitespace();
        let constructor = tokens
            .next()
            .ok_or_else(|| Error::at(decl.line, "empty signal declaration"))?;
        match constructor {
            "slide" => self.parse_slide(tokens, decl.line, bpm),
            "env" | "adsr" => Err(Error::at(
                line,
                format!("signal '~{}' is an envelope, not a slide", name),
            )),
            "lfo" => Err(Error::at(
                line,
                format!("signal '~{}' is an lfo, not a slide", name),
            )),
            other => Err(Error::at(
                decl.line,
                format!("unknown signal constructor '{}'", other),
            )),
        }
    }

    /// Parse an `lfo` declaration's arguments into a recipe.
    ///
    /// Arguments are parsed in the command's dynamic scope. `&` slot
    /// references and `~` signal references are rejected because the arguments
    /// are evaluated as constant scalars/durations. Exactly one of `rate` and
    /// `period` is required.
    fn parse_lfo<'a>(
        &self,
        tokens: impl Iterator<Item = &'a str>,
        line: usize,
        bpm: f64,
    ) -> Result<LfoRecipe> {
        let mut shape: Option<LfoShape> = None;
        let mut rate: Option<Expr> = None;
        let mut period: Option<&str> = None;
        let mut phase: Option<f64> = None;
        let mut sync: Option<LfoSync> = None;
        let mut seed: Option<i64> = None;
        for token in tokens {
            let (name, value) = token.split_once('=').ok_or_else(|| {
                Error::at(line, format!("expected NAME=VALUE, found '{}'", token))
            })?;
            match name {
                "shape" => {
                    if shape.is_some() {
                        return Err(Error::at(line, "duplicate lfo parameter 'shape'"));
                    }
                    shape = Some(LfoShape::parse(value, line)?);
                }
                "rate" => {
                    if rate.is_some() {
                        return Err(Error::at(line, "duplicate lfo parameter 'rate'"));
                    }
                    rate = Some(params::parse_hz(value, line)?);
                }
                "period" => {
                    if period.is_some() {
                        return Err(Error::at(line, "duplicate lfo parameter 'period'"));
                    }
                    period = Some(value);
                }
                "phase" => {
                    if phase.is_some() {
                        return Err(Error::at(line, "duplicate lfo parameter 'phase'"));
                    }
                    phase = Some(self.scalar_expr_value(value, line)?);
                }
                "sync" => {
                    if sync.is_some() {
                        return Err(Error::at(line, "duplicate lfo parameter 'sync'"));
                    }
                    sync = Some(LfoSync::parse(value, line)?);
                }
                "seed" => {
                    if seed.is_some() {
                        return Err(Error::at(line, "duplicate lfo parameter 'seed'"));
                    }
                    seed = Some(self.scalar_int_value(value, line)?);
                }
                other => {
                    return Err(Error::at(
                        line,
                        format!("unknown lfo parameter '{}'", other),
                    ))
                }
            }
        }
        let shape = shape.ok_or_else(|| Error::at(line, "lfo requires a shape parameter"))?;
        let freq = match (rate, period) {
            (Some(expr), None) => {
                let value = self.eval_slot_free(&expr, line)?;
                if !(value.is_finite() && value > 0.0) {
                    return Err(Error::at(
                        line,
                        "lfo rate must be a finite positive frequency",
                    ));
                }
                value
            }
            (None, Some(value)) => {
                let seconds = self.lfo_period_seconds(value, line, bpm)?;
                if !(seconds.is_finite() && seconds > 0.0) {
                    return Err(Error::at(
                        line,
                        "lfo period must be a finite positive duration",
                    ));
                }
                1.0 / seconds
            }
            (Some(_), Some(_)) => {
                return Err(Error::at(
                    line,
                    "lfo requires exactly one of 'rate' or 'period', not both",
                ))
            }
            (None, None) => {
                return Err(Error::at(
                    line,
                    "lfo requires exactly one of 'rate' or 'period'",
                ))
            }
        };
        let phase = phase.unwrap_or(0.0).rem_euclid(1.0);
        Ok(LfoRecipe {
            shape,
            freq,
            phase,
            sync: sync.unwrap_or(LfoSync::Key),
            seed: seed.unwrap_or(0),
        })
    }

    /// Evaluate an `lfo period` argument to seconds.
    ///
    /// The ordinary typed-duration grammar is tried first, so `0.5b`, `2s`,
    /// `10ms`, and expression forms such as `1b*2` all work. A `FRACTION UNIT`
    /// form that the grammar would read as `NUM / DURATION` (for example
    /// `1/2b`) is accepted as `(1/2)` of that unit.
    fn lfo_period_seconds(&self, value: &str, line: usize, bpm: f64) -> Result<f64> {
        params::parse_duration_seconds(value, line, bpm)
    }

    /// Evaluate a slot-free scalar expression, rejecting `&` references.
    fn scalar_expr_value(&self, source: &str, line: usize) -> Result<f64> {
        let expr = expr::parse_expr(source, line)?;
        if !expr.slots().is_empty() {
            return Err(Error::at(
                line,
                "an lfo argument cannot reference a sequence",
            ));
        }
        self.eval_slot_free(&expr, line)
    }

    fn eval_slot_free(&self, expr: &Expr, line: usize) -> Result<f64> {
        expr::eval(expr, line, &|_| None)?
            .ok_or_else(|| Error::at(line, "an lfo argument must not be a rest"))
    }

    /// Evaluate a slot-free integer expression.
    fn scalar_int_value(&self, source: &str, line: usize) -> Result<i64> {
        let value = self.scalar_expr_value(source, line)?;
        exact_int(value).ok_or_else(|| Error::at(line, "lfo seed must be an exact integer"))
    }

    fn signal_decl(&self, name: &str, line: usize) -> Result<&SignalDecl> {
        self.signals
            .get(name)
            .ok_or_else(|| Error::at(line, format!("undefined signal '~{}'", name)))
    }

    /// Parse an `env` (or `adsr` alias) declaration's arguments into a recipe.
    ///
    /// The five parameters may appear in any order. Which of them are present
    /// selects one of three valid families: one-shot (`decay` only), gated
    /// decay-sustain (`decay` and `sustain`), or gated attack-release
    /// (`release` without `decay`). Every other combination is rejected with a
    /// diagnostic at the declaration's line.
    fn parse_env<'a>(
        &self,
        tokens: impl Iterator<Item = &'a str>,
        line: usize,
        bpm: f64,
    ) -> Result<EnvelopeRecipe> {
        let mut attack: Option<(f64, Curve)> = None;
        let mut hold: Option<f64> = None;
        let mut decay: Option<(f64, Curve)> = None;
        let mut sustain: Option<f64> = None;
        let mut release: Option<(f64, Curve)> = None;
        for token in tokens {
            let (name, value) = token.split_once('=').ok_or_else(|| {
                Error::at(line, format!("expected NAME=VALUE, found '{}'", token))
            })?;
            match name {
                "attack" => {
                    if attack.is_some() {
                        return Err(Error::at(line, "duplicate env parameter 'attack'"));
                    }
                    attack = Some(self.curve_duration(value, line, bpm)?);
                }
                "hold" => {
                    if hold.is_some() {
                        return Err(Error::at(line, "duplicate env parameter 'hold'"));
                    }
                    if value.contains(':') {
                        return Err(Error::at(
                            line,
                            "env parameter 'hold' does not accept a curve modifier",
                        ));
                    }
                    let expr = params::parse_timed_expr(value, line)?;
                    hold = Some(self.const_duration_value(&expr, line, bpm)?);
                }
                "decay" => {
                    if decay.is_some() {
                        return Err(Error::at(line, "duplicate env parameter 'decay'"));
                    }
                    decay = Some(self.curve_duration(value, line, bpm)?);
                }
                "sustain" => {
                    if sustain.is_some() {
                        return Err(Error::at(line, "duplicate env parameter 'sustain'"));
                    }
                    sustain = Some(self.parse_scalar(value, line)?);
                }
                "release" => {
                    if release.is_some() {
                        return Err(Error::at(line, "duplicate env parameter 'release'"));
                    }
                    release = Some(self.curve_duration(value, line, bpm)?);
                }
                other => {
                    return Err(Error::at(
                        line,
                        format!("unknown env parameter '{}'", other),
                    ))
                }
            }
        }
        if let Some(value) = sustain {
            if !value.is_finite() {
                return Err(Error::at(line, "sustain must be finite"));
            }
        }

        let has_attack = attack.is_some();
        let has_hold = hold.is_some();
        let has_decay = decay.is_some();
        let has_sustain = sustain.is_some();
        let has_release = release.is_some();
        let any = has_attack || has_hold || has_decay || has_sustain || has_release;
        if !any {
            return Err(Error::at(line, "env requires at least one parameter"));
        }
        if has_hold && !has_decay {
            return Err(Error::at(line, "env parameter 'hold' requires 'decay'"));
        }
        if has_sustain && !has_decay {
            return Err(Error::at(line, "env parameter 'sustain' requires 'decay'"));
        }
        if has_decay && has_release && !has_sustain {
            return Err(Error::at(
                line,
                "env with 'decay' and 'release' requires 'sustain'",
            ));
        }
        if has_attack && !has_decay && !has_release {
            return Err(Error::at(
                line,
                "env with 'attack' requires 'decay' or 'release'",
            ));
        }

        let (attack, attack_curve) = attack.unwrap_or((0.0, Curve::Lin));
        let hold = hold.unwrap_or(0.0);
        let (decay, decay_curve) = decay.unwrap_or((0.0, Curve::Lin));
        let mode = if has_release && !has_decay {
            // Gated attack-release shapes: `R` and `AR`.
            let (release, release_curve) = release.unwrap();
            EnvelopeMode::Gated {
                sustain: 1.0,
                release,
                release_curve,
            }
        } else if has_sustain {
            // Gated decay-sustain shapes: `DS` through `AHDSR`.
            let (release, release_curve) = release.unwrap_or((0.0, Curve::Lin));
            EnvelopeMode::Gated {
                sustain: sustain.unwrap(),
                release,
                release_curve,
            }
        } else {
            // One-shot shapes: `D`, `AD`, `HD`, and `AHD`.
            EnvelopeMode::OneShot
        };
        Ok(EnvelopeRecipe {
            attack,
            attack_curve,
            hold,
            decay,
            decay_curve,
            mode,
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
        Ok((self.const_duration_value(&expr, line, bpm)?, curve))
    }

    /// Evaluate a signal duration expression that must be a constant
    /// non-negative duration with a beat, second, or millisecond unit.
    fn const_duration_value(&self, expr: &TimedExpr, line: usize, bpm: f64) -> Result<f64> {
        if !expr.slots().is_empty() {
            return Err(Error::at(
                line,
                "a signal duration cannot reference a sequence",
            ));
        }
        match params::eval_timed(expr, line, bpm, &|_| None)? {
            Some(TimedValue::Dur(seconds)) if seconds.is_finite() && seconds >= 0.0 => Ok(seconds),
            Some(TimedValue::Dur(_)) => Err(Error::at(
                line,
                "a signal duration must be a finite non-negative duration",
            )),
            Some(TimedValue::Num(_)) => Err(Error::at(
                line,
                "a signal duration must have a 'b', 's', or 'ms' unit",
            )),
            None => Err(Error::at(line, "a signal duration must not be a rest")),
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

    fn finish(mut self) -> Result<Render> {
        let (sample_rate, channels, _bits) = self.output_settings(1)?;
        self.sample_rate = sample_rate;
        self.channels = channels;

        self.commit_pattern()?;

        let sr = sample_rate as f64;

        if uses_score_buses(&self.patterns, &self.buses) {
            let (bpm, bpm_line) = self.eval_number("bpm", None, 1)?;
            if !(bpm.is_finite() && bpm > 0.0) {
                return Err(Error::at(bpm_line, "bpm must be a finite positive number"));
            }
            let mut bus_templates = Vec::with_capacity(self.buses.len());
            for bus in &self.buses {
                let mut compiler = BlockCompiler::new_bus_block(&self, bus, bpm, sr);
                if let Some(tail) = &bus.tail {
                    let mut stack = Vec::new();
                    let expanded = self.expand(tail, bus.line, None, &mut stack)?;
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
            );
        }

        let mut starts: Vec<Option<usize>> = Vec::with_capacity(self.patterns.len());
        let mut score_time = 0.0f64;
        for pattern in &self.patterns {
            let start = (score_time * sr).round();
            if start.is_finite() && start >= 0.0 {
                starts.push(Some(start as usize));
            } else {
                starts.push(None);
            }
            score_time += pattern.logical_duration;
        }

        let buffers: Vec<Option<(usize, Vec<Frame>)>> = if self.patterns.len() <= 1 {
            self.patterns
                .iter_mut()
                .zip(starts)
                .map(|(pattern, start)| match start {
                    Some(start) => Ok(Some((start, synthesize_pattern(pattern, sr, start)?))),
                    None => Ok(None),
                })
                .collect::<Result<Vec<_>>>()?
        } else {
            std::thread::scope(|scope| {
                let handles: Vec<_> = self
                    .patterns
                    .iter_mut()
                    .zip(starts)
                    .map(|(pattern, start)| {
                        scope.spawn(move || match start {
                            Some(start) => {
                                Ok(Some((start, synthesize_pattern(pattern, sr, start)?)))
                            }
                            None => Ok(None),
                        })
                    })
                    .collect();
                handles
                    .into_iter()
                    .map(|handle| handle.join().expect("pattern synthesis thread panicked"))
                    .collect::<Result<Vec<_>>>()
            })?
        };

        let mut mix: Vec<Frame> = Vec::new();
        for item in buffers.into_iter().flatten() {
            let (start, buffer) = item;
            if !buffer.is_empty() {
                let end = start.saturating_add(buffer.len());
                if mix.len() < end {
                    mix.resize(end, [0.0; 2]);
                }
                for (offset, frame) in buffer.iter().enumerate() {
                    mix[start + offset][0] += frame[0];
                    mix[start + offset][1] += frame[1];
                }
            }
        }

        for (index, frame) in mix.iter().enumerate() {
            for (channel, sample) in frame.iter().enumerate() {
                if !sample.is_finite() || *sample < -1.0 || *sample > 1.0 {
                    return Err(Error::new(format!(
                        "mix sample {} channel {} is out of range ({})",
                        index, channel, sample
                    )));
                }
            }
        }

        // Convert the stereo mix to the requested channel layout. `ch=1`
        // downmixes; `ch=2` interleaves `[L, R]`.
        let mut samples = Vec::with_capacity(mix.len() * channels as usize);
        for frame in &mix {
            if channels == 2 {
                samples.push(frame[0]);
                samples.push(frame[1]);
            } else {
                samples.push(0.5 * (frame[0] + frame[1]));
            }
        }
        Ok(Render {
            samples,
            sample_rate: self.sample_rate,
            channels: self.channels,
        })
    }
}

/// Reject internal sentinel bytes in a context that requires a scalar value.
fn reject_sentinels(text: &str, line: usize) -> Result<()> {
    if text.contains('\u{1}') {
        return Err(Error::at(
            line,
            "a block signal tap or $pitch/$amp cannot be used where a scalar value is required",
        ));
    }
    Ok(())
}

/// Attach an evaluation backtrace to an expansion error.
/// Return the inner text of a `${...}` expansion and the index just past `}`.
///
/// `open` points at the `$`; braces nest so `${a=${b=1}}` scans as one span.
/// An unclosed `${` is a compile error at the referencing line.
fn braced_span<'a>(
    source: &'a str,
    open: usize,
    line: usize,
    stack: &[VarFrame],
) -> Result<(&'a str, usize)> {
    let bytes = source.as_bytes();
    let start = open + 2;
    let mut depth = 1i32;
    let mut index = start;
    while index < bytes.len() {
        match bytes[index] {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Ok((&source[start..index], index + 1));
                }
            }
            _ => {}
        }
        index += 1;
    }
    Err(trace_error(line, "unclosed '${' variable expansion", stack))
}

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

/// Render one committed pattern into a stereo buffer.
///
/// `: sine` voices and voice-only block voices sum directly into the mix; bus
/// commands render each voice's pre-bus section, sum them into a command bus,
/// and run the post-bus section once.
fn synthesize_pattern(
    pattern: &mut Pattern,
    sample_rate: f64,
    score_start_sample: usize,
) -> Result<Vec<Frame>> {
    let bus_flags: Vec<bool> = pattern.commands.iter().map(|meta| meta.bus).collect();
    let mut mix = vec![[0.0f64; 2]; pattern.rendered_len];
    // The shortest length the rendered buffer may trim to.
    let mut floor = 0usize;
    for voice in &mut pattern.voices {
        let end = voice.end.min(mix.len());
        floor = floor.max(end);
        if end <= voice.start {
            continue;
        }
        // Bus voices are handled in the command pass below.
        if bus_flags.get(voice.command).copied().unwrap_or(false) {
            continue;
        }
        let refs = VoiceRefs {
            pitch: Some(&voice.pitch),
            transpose: Some(&voice.transpose),
            amp: Some(&voice.amp),
            gate: voice.gate,
            pitch_offset: 0.0,
        };
        match &mut voice.program {
            None => {
                synthesize_sine_voice(voice, &refs, &mut mix, sample_rate, score_start_sample, end)?
            }
            Some(program) => {
                let template = program.template.clone();
                let mut states = make_states(
                    &template.pre_bus.nodes,
                    sample_rate,
                    program.voice_index,
                    0,
                    0.0,
                );
                let mut taps = vec![[0.0f64; 2]; template.pre_bus.tap_count];
                execute_program(
                    &template.pre_bus.nodes,
                    &mut states,
                    &program.mods,
                    &refs,
                    &mut mix,
                    voice.start,
                    end,
                    score_start_sample,
                    sample_rate,
                    None,
                    [1.0, 1.0],
                    &mut taps,
                    &template.pre_bus.feedback_latches,
                    &[],
                )?;
            }
        }
    }

    for index in 0..pattern.commands.len() {
        if !pattern.commands[index].bus {
            continue;
        }
        let Some(template) = pattern.commands[index].template.clone() else {
            continue;
        };
        let unison = template.unison;
        let mut bus = vec![[0.0f64; 2]; pattern.rendered_len];
        for voice in pattern
            .voices
            .iter_mut()
            .filter(|voice| voice.command == index)
        {
            let end = voice.end.min(bus.len());
            if end <= voice.start {
                continue;
            }
            let Some(program) = &voice.program else {
                continue;
            };
            let count = unison.count.max(1);
            for sub in 0..count {
                // Symmetric spread position: 0 for a single sub-voice, else
                // `2k/(N-1) - 1` in `[-1, 1]`.
                let position = if count == 1 {
                    0.0
                } else {
                    2.0 * sub as f64 / (count as f64 - 1.0) - 1.0
                };
                let (left, right) = balance(position * unison.spread);
                let gain = [left / count as f64, right / count as f64];
                let pitch_offset =
                    position * unison.detune / 2.0 + if sub >= 1 { unison.transpose } else { 0.0 };
                let phase_offset = sub as f64 * unison.phase / count as f64;
                let refs = VoiceRefs {
                    pitch: Some(&voice.pitch),
                    transpose: Some(&voice.transpose),
                    amp: Some(&voice.amp),
                    gate: voice.gate,
                    pitch_offset,
                };
                let mut states = make_states(
                    &template.pre_bus.nodes,
                    sample_rate,
                    program.voice_index,
                    sub as u64,
                    phase_offset,
                );
                let mut taps = vec![[0.0f64; 2]; template.pre_bus.tap_count];
                execute_program(
                    &template.pre_bus.nodes,
                    &mut states,
                    &program.mods,
                    &refs,
                    &mut bus,
                    voice.start,
                    end,
                    score_start_sample,
                    sample_rate,
                    None,
                    gain,
                    &mut taps,
                    &template.pre_bus.feedback_latches,
                    &[],
                )?;
            }
        }
        let refs = VoiceRefs::none();
        let mut states: Vec<NodeState> = template
            .post_bus
            .nodes
            .iter()
            .map(|node| make_state(node, sample_rate, 0, 0, 0.0))
            .collect();
        let meta = &pattern.commands[index];
        let mut taps = vec![[0.0f64; 2]; template.post_bus.tap_count];
        let reached = execute_post_bus(
            &template.post_bus.nodes,
            &mut states,
            &meta.post_mods,
            &refs,
            &bus,
            &mut mix,
            meta.active_end,
            meta.max_end,
            meta.quiet_samples,
            score_start_sample,
            sample_rate,
            &mut taps,
            &template.post_bus.feedback_latches,
            &[],
            &mut [],
        )?;
        floor = floor.max(reached);
    }

    // Trim trailing silence, keeping at least every command's active end.
    if let Some(active) = pattern.commands.iter().map(|meta| meta.active_end).max() {
        floor = floor.max(active);
    }
    let last_audible = mix
        .iter()
        .rposition(|frame| frame[0].abs() > 1e-5 || frame[1].abs() > 1e-5)
        .map(|index| index + 1)
        .unwrap_or(0);
    let final_len = floor.max(last_audible).min(mix.len());
    mix.truncate(final_len);
    Ok(mix)
}

/// Render a `: sine` voice, or a block voice with no program, into `buffer`.
#[allow(clippy::needless_range_loop)]
fn synthesize_sine_voice(
    voice: &Voice,
    refs: &VoiceRefs,
    buffer: &mut [Frame],
    sample_rate: f64,
    score_start_sample: usize,
    end: usize,
) -> Result<()> {
    let mut phase = 0.0f64;
    for sample in voice.start..end {
        let elapsed = (sample - voice.start) as f64 / sample_rate;
        let score_seconds = (score_start_sample + sample) as f64 / sample_rate;
        let pitch = voice
            .pitch
            .eval(sample, elapsed, score_seconds, refs, voice.line, &[])?;
        let transpose =
            voice
                .transpose
                .eval(sample, elapsed, score_seconds, refs, voice.line, &[])?;
        let amp = voice
            .amp
            .eval(sample, elapsed, score_seconds, refs, voice.line, &[])?;
        let midi = pitch + transpose;
        if !midi.is_finite() {
            return Err(Error::at(
                voice.line,
                "pitch produced an invalid MIDI value",
            ));
        }
        if !amp.is_finite() {
            return Err(Error::at(voice.line, "amp produced a non-finite value"));
        }
        let freq = params::midi_to_freq(midi.clamp(0.0, 127.0));
        let value = (std::f64::consts::TAU * phase).sin() * amp;
        buffer[sample][0] += value;
        buffer[sample][1] += value;
        phase += freq / sample_rate;
    }
    Ok(())
}

// --- Score-level buses ---

/// Build runtime tracks for a post-bus section's resolved modulatable
/// parameters. Post-bus expressions may reference only literals, LFOs,
/// post-bus taps, and arithmetic over them.
fn build_post_bus_tracks(signals: &[ResolvedSignal]) -> Vec<SignalTrack> {
    signals.iter().map(build_post_bus_track).collect()
}

fn build_post_bus_track(signal: &ResolvedSignal) -> SignalTrack {
    match signal {
        ResolvedSignal::Num(value) => SignalTrack::Const(*value),
        ResolvedSignal::Lfo(recipe) => SignalTrack::Lfo(*recipe),
        ResolvedSignal::Tap { id, .. } => SignalTrack::Tap(*id),
        ResolvedSignal::Neg(e) => match build_post_bus_track(e) {
            SignalTrack::Const(v) => SignalTrack::Const(-v),
            inner => SignalTrack::Neg(Box::new(inner)),
        },
        ResolvedSignal::Add(a, b) => match (build_post_bus_track(a), build_post_bus_track(b)) {
            (SignalTrack::Const(x), SignalTrack::Const(y)) => SignalTrack::Const(x + y),
            (x, SignalTrack::Const(0.0)) => x,
            (SignalTrack::Const(0.0), y) => y,
            (a, b) => SignalTrack::Add(Box::new(a), Box::new(b)),
        },
        ResolvedSignal::Sub(a, b) => match (build_post_bus_track(a), build_post_bus_track(b)) {
            (SignalTrack::Const(x), SignalTrack::Const(y)) => SignalTrack::Const(x - y),
            (x, SignalTrack::Const(0.0)) => x,
            (a, b) => SignalTrack::Sub(Box::new(a), Box::new(b)),
        },
        ResolvedSignal::Mul(a, b) => match (build_post_bus_track(a), build_post_bus_track(b)) {
            (SignalTrack::Const(x), SignalTrack::Const(y)) => SignalTrack::Const(x * y),
            (x, SignalTrack::Const(1.0)) => x,
            (SignalTrack::Const(1.0), y) => y,
            (a, b) => SignalTrack::Mul(Box::new(a), Box::new(b)),
        },
        ResolvedSignal::Div(a, b) => match (build_post_bus_track(a), build_post_bus_track(b)) {
            (SignalTrack::Const(x), SignalTrack::Const(y)) if y != 0.0 => {
                SignalTrack::Const(x / y)
            }
            (x, SignalTrack::Const(1.0)) => x,
            (a, b) => SignalTrack::Div(Box::new(a), Box::new(b)),
        },
        // Slots, envelopes, slides, and voice bindings are rejected at compile
        // time in post-bus sections; a constant keeps this total.
        _ => SignalTrack::Const(0.0),
    }
}

/// One command's rendered output in the bus path.
struct CommandOutput {
    /// Pattern-relative primary output.
    buffer: Vec<Frame>,
    /// Pattern-relative `send` buffers, keyed by target bus name.
    sends: Vec<(String, Vec<Frame>)>,
}

/// True when a score uses any score-level bus feature and so needs the graph.
fn uses_score_buses(patterns: &[Pattern], buses: &[BusBlock]) -> bool {
    if !buses.is_empty() {
        return true;
    }
    for pattern in patterns {
        for meta in &pattern.commands {
            if meta.route != "master" || !meta.sends.is_empty() {
                return true;
            }
            if let Some(template) = &meta.template {
                if !template.post_bus.send_targets.is_empty()
                    || !template.pre_bus.bus_reads.is_empty()
                    || !template.post_bus.bus_reads.is_empty()
                {
                    return true;
                }
            }
        }
    }
    false
}

/// Trim a buffer to its last sample where either channel exceeds `1e-5`.
fn trim_silence(buffer: &mut Vec<Frame>) {
    let last = buffer
        .iter()
        .rposition(|frame| frame[0].abs() > 1e-5 || frame[1].abs() > 1e-5)
        .map(|index| index + 1)
        .unwrap_or(0);
    buffer.truncate(last);
}

/// Sum `source` into `buffer` at `start`, growing `buffer` as needed.
fn add_into(buffer: &mut Vec<Frame>, start: usize, source: &[Frame]) {
    if source.is_empty() {
        return;
    }
    let end = start + source.len();
    if buffer.len() < end {
        buffer.resize(end, [0.0; 2]);
    }
    for (offset, frame) in source.iter().enumerate() {
        buffer[start + offset][0] += frame[0];
        buffer[start + offset][1] += frame[1];
    }
}

/// Sum `source` scaled by `gain` into `buffer` at `start`, growing `buffer` as needed.
fn add_scaled_into(buffer: &mut Vec<Frame>, start: usize, source: &[Frame], gain: f64) {
    if source.is_empty() {
        return;
    }
    let end = start + source.len();
    if buffer.len() < end {
        buffer.resize(end, [0.0; 2]);
    }
    for (offset, frame) in source.iter().enumerate() {
        buffer[start + offset][0] += frame[0] * gain;
        buffer[start + offset][1] += frame[1] * gain;
    }
}

/// Resolve a template's `@bus` read names into slices of the global buffers.
fn resolve_bus_reads<'a>(
    names: &[String],
    bus_buffers: &'a [Vec<Frame>],
    bus_index: &HashMap<String, usize>,
) -> Vec<&'a [Frame]> {
    names
        .iter()
        .map(|name| {
            bus_index
                .get(name)
                .map(|&index| bus_buffers[index].as_slice())
                .unwrap_or(&[])
        })
        .collect()
}

/// Render every voice of one command into `out` (pattern-relative).
fn render_command_voices(
    pattern: &Pattern,
    index: usize,
    sample_rate: f64,
    score_start_sample: usize,
    out: &mut [Frame],
    bus_reads: &[&[Frame]],
) -> Result<()> {
    let is_bus = pattern.commands[index].bus;
    let template = pattern.commands[index].template.clone();
    let unison = template.as_ref().map(|t| t.unison).unwrap_or_default();
    for voice in pattern.voices.iter().filter(|v| v.command == index) {
        let end = voice.end.min(out.len());
        if end <= voice.start {
            continue;
        }
        if is_bus {
            let Some(program) = &voice.program else {
                continue;
            };
            let t = program.template.clone();
            let count = unison.count.max(1);
            for sub in 0..count {
                let position = if count == 1 {
                    0.0
                } else {
                    2.0 * sub as f64 / (count as f64 - 1.0) - 1.0
                };
                let (left, right) = balance(position * unison.spread);
                let gain = [left / count as f64, right / count as f64];
                let pitch_offset =
                    position * unison.detune / 2.0 + if sub >= 1 { unison.transpose } else { 0.0 };
                let phase_offset = sub as f64 * unison.phase / count as f64;
                let refs = VoiceRefs {
                    pitch: Some(&voice.pitch),
                    transpose: Some(&voice.transpose),
                    amp: Some(&voice.amp),
                    gate: voice.gate,
                    pitch_offset,
                };
                let mut states = make_states(
                    &t.pre_bus.nodes,
                    sample_rate,
                    program.voice_index,
                    sub as u64,
                    phase_offset,
                );
                let mut taps = vec![[0.0f64; 2]; t.pre_bus.tap_count];
                execute_program(
                    &t.pre_bus.nodes,
                    &mut states,
                    &program.mods,
                    &refs,
                    out,
                    voice.start,
                    end,
                    score_start_sample,
                    sample_rate,
                    None,
                    gain,
                    &mut taps,
                    &t.pre_bus.feedback_latches,
                    bus_reads,
                )?;
            }
        } else {
            let refs = VoiceRefs {
                pitch: Some(&voice.pitch),
                transpose: Some(&voice.transpose),
                amp: Some(&voice.amp),
                gate: voice.gate,
                pitch_offset: 0.0,
            };
            match &voice.program {
                None => {
                    synthesize_sine_voice(voice, &refs, out, sample_rate, score_start_sample, end)?
                }
                Some(program) => {
                    let t = program.template.clone();
                    let mut states =
                        make_states(&t.pre_bus.nodes, sample_rate, program.voice_index, 0, 0.0);
                    let mut taps = vec![[0.0f64; 2]; t.pre_bus.tap_count];
                    execute_program(
                        &t.pre_bus.nodes,
                        &mut states,
                        &program.mods,
                        &refs,
                        out,
                        voice.start,
                        end,
                        score_start_sample,
                        sample_rate,
                        None,
                        [1.0, 1.0],
                        &mut taps,
                        &t.pre_bus.feedback_latches,
                        bus_reads,
                    )?;
                }
            }
        }
    }
    Ok(())
}

/// Render one command (voices plus post-bus) into a pattern-relative buffer.
fn render_command(
    pattern: &Pattern,
    index: usize,
    sample_rate: f64,
    score_start_sample: usize,
    bus_buffers: &[Vec<Frame>],
    bus_index: &HashMap<String, usize>,
) -> Result<CommandOutput> {
    let meta = &pattern.commands[index];
    let template = meta.template.clone();
    let mut buffer = vec![[0.0f64; 2]; meta.max_end];
    let mut sends = Vec::new();
    match &template {
        Some(t) if t.has_bus => {
            let pre_reads = resolve_bus_reads(&t.pre_bus.bus_reads, bus_buffers, bus_index);
            let post_reads = resolve_bus_reads(&t.post_bus.bus_reads, bus_buffers, bus_index);
            let mut command_bus = vec![[0.0f64; 2]; meta.active_end];
            render_command_voices(
                pattern,
                index,
                sample_rate,
                score_start_sample,
                &mut command_bus,
                &pre_reads,
            )?;
            let meta = &pattern.commands[index];
            let refs = VoiceRefs::none();
            let mut states = make_states(&t.post_bus.nodes, sample_rate, 0, 0, 0.0);
            let mut taps = vec![[0.0f64; 2]; t.post_bus.tap_count];
            let mut send_buffers: Vec<Vec<Frame>> = t
                .post_bus
                .send_targets
                .iter()
                .map(|_| vec![[0.0f64; 2]; meta.max_end])
                .collect();
            let reached = execute_post_bus(
                &t.post_bus.nodes,
                &mut states,
                &meta.post_mods,
                &refs,
                &command_bus,
                &mut buffer,
                meta.active_end,
                meta.max_end,
                meta.quiet_samples,
                score_start_sample,
                sample_rate,
                &mut taps,
                &t.post_bus.feedback_latches,
                &post_reads,
                &mut send_buffers,
            )?;
            buffer.truncate(reached);
            for (target, mut send) in t.post_bus.send_targets.iter().cloned().zip(send_buffers) {
                trim_silence(&mut send);
                if !send.is_empty() {
                    sends.push((target, send));
                }
            }
        }
        _ => {
            let reads = template
                .as_ref()
                .map(|t| resolve_bus_reads(&t.pre_bus.bus_reads, bus_buffers, bus_index))
                .unwrap_or_default();
            render_command_voices(
                pattern,
                index,
                sample_rate,
                score_start_sample,
                &mut buffer,
                &reads,
            )?;
            let active_end = pattern.commands[index].active_end;
            let last_audible = buffer
                .iter()
                .rposition(|frame| frame[0].abs() > 1e-5 || frame[1].abs() > 1e-5)
                .map(|idx| idx + 1)
                .unwrap_or(0);
            buffer.truncate(active_end.max(last_audible).min(buffer.len()));
        }
    }
    Ok(CommandOutput { buffer, sends })
}

/// Render a defined `@NAME:` bus strip from its accumulated input buffer.
fn render_bus(
    template: &BlockTemplate,
    input: &[Frame],
    active_end: usize,
    sr: f64,
    bus_buffers: &[Vec<Frame>],
    bus_index: &HashMap<String, usize>,
) -> Result<CommandOutput> {
    if active_end == 0 {
        return Ok(CommandOutput {
            buffer: Vec::new(),
            sends: Vec::new(),
        });
    }
    let tail_samples = (template.tail * sr).round() as usize;
    let max_end = active_end + tail_samples;
    let quiet = ((0.1 * sr).round() as usize)
        .max(max_chain_delay_samples(&template.post_bus.nodes))
        + 1;
    let mut out = vec![[0.0f64; 2]; max_end];
    let refs = VoiceRefs::none();
    let mut states = make_states(&template.post_bus.nodes, sr, 0, 0, 0.0);
    let mut taps = vec![[0.0f64; 2]; template.post_bus.tap_count];
    let mut send_buffers: Vec<Vec<Frame>> = template
        .post_bus
        .send_targets
        .iter()
        .map(|_| vec![[0.0f64; 2]; max_end])
        .collect();
    let post_mods = build_post_bus_tracks(&template.post_bus.mods);
    let post_reads = resolve_bus_reads(&template.post_bus.bus_reads, bus_buffers, bus_index);
    let reached = execute_post_bus(
        &template.post_bus.nodes,
        &mut states,
        &post_mods,
        &refs,
        input,
        &mut out,
        active_end,
        max_end,
        quiet,
        0,
        sr,
        &mut taps,
        &template.post_bus.feedback_latches,
        &post_reads,
        &mut send_buffers,
    )?;
    out.truncate(reached);
    let mut sends = Vec::new();
    for (target, mut send) in template
        .post_bus
        .send_targets
        .iter()
        .cloned()
        .zip(send_buffers)
    {
        trim_silence(&mut send);
        if !send.is_empty() {
            sends.push((target, send));
        }
    }
    Ok(CommandOutput { buffer: out, sends })
}

/// Render a score whose commands and `@bus:` blocks form a routing graph.
fn render_with_buses(
    patterns: Vec<Pattern>,
    buses: &[BusBlock],
    bus_templates: &[BlockTemplate],
    sample_rate: u32,
    channels: u16,
    sr: f64,
) -> Result<Render> {
    let mut starts = Vec::with_capacity(patterns.len());
    let mut score_time = 0.0f64;
    for pattern in &patterns {
        let start = (score_time * sr).round();
        starts.push(if start.is_finite() && start >= 0.0 {
            start as usize
        } else {
            0
        });
        score_time += pattern.logical_duration;
    }

    // Bus list: `master`, defined buses (source order), then referenced-only.
    let mut bus_names: Vec<String> = vec!["master".to_string()];
    let mut bus_def: Vec<Option<usize>> = vec![buses.iter().position(|b| b.name == "master")];
    let mut bus_index: HashMap<String, usize> = HashMap::new();
    bus_index.insert("master".to_string(), 0);
    for (i, bus) in buses.iter().enumerate() {
        if bus_index.contains_key(&bus.name) {
            continue;
        }
        bus_index.insert(bus.name.clone(), bus_names.len());
        bus_names.push(bus.name.clone());
        bus_def.push(Some(i));
    }
    let mut referenced: Vec<String> = Vec::new();
    let note = |name: &str, referenced: &mut Vec<String>| {
        if !bus_index.contains_key(name) && !referenced.iter().any(|n| n == name) {
            referenced.push(name.to_string());
        }
    };
    for pattern in &patterns {
        for meta in &pattern.commands {
            note(&meta.route, &mut referenced);
            for (target, _) in &meta.sends {
                note(target, &mut referenced);
            }
            if let Some(t) = &meta.template {
                for target in &t.post_bus.send_targets {
                    note(target, &mut referenced);
                }
                for name in t
                    .pre_bus
                    .bus_reads
                    .iter()
                    .chain(t.post_bus.bus_reads.iter())
                {
                    note(name, &mut referenced);
                }
            }
        }
    }
    for (i, bus) in buses.iter().enumerate() {
        let template = &bus_templates[i];
        if bus.name != "master" {
            note(bus.route.as_deref().unwrap_or("master"), &mut referenced);
        }
        for target in &template.post_bus.send_targets {
            note(target, &mut referenced);
        }
        for name in &template.post_bus.bus_reads {
            note(name, &mut referenced);
        }
    }
    for name in referenced {
        bus_index.insert(name.clone(), bus_names.len());
        bus_names.push(name);
        bus_def.push(None);
    }

    // Command nodes, in pattern/command source order.
    let mut command_refs: Vec<(usize, usize)> = Vec::new();
    for (p, pattern) in patterns.iter().enumerate() {
        for c in 0..pattern.commands.len() {
            command_refs.push((p, c));
        }
    }
    let command_count = command_refs.len();
    let node_count = command_count + bus_names.len();

    let mut adjacency: Vec<Vec<usize>> = vec![Vec::new(); node_count];
    let mut indegree = vec![0usize; node_count];
    let mut seen_edges: std::collections::HashSet<(usize, usize)> =
        std::collections::HashSet::new();
    let mut add_edge =
        |from: usize, to: usize, adjacency: &mut Vec<Vec<usize>>, indegree: &mut Vec<usize>| {
            if seen_edges.insert((from, to)) {
                adjacency[from].push(to);
                indegree[to] += 1;
            }
        };

    let mut cmd_node = 0usize;
    for (p, pattern) in patterns.iter().enumerate() {
        for (c, meta) in pattern.commands.iter().enumerate() {
            let node = cmd_node;
            cmd_node += 1;
            let _ = (p, c);
            if let Some(&dest) = bus_index.get(&meta.route) {
                add_edge(node, command_count + dest, &mut adjacency, &mut indegree);
            }
            for (target, _) in &meta.sends {
                if let Some(&dest) = bus_index.get(target) {
                    add_edge(node, command_count + dest, &mut adjacency, &mut indegree);
                }
            }
            if let Some(t) = &meta.template {
                for target in &t.post_bus.send_targets {
                    if let Some(&dest) = bus_index.get(target) {
                        add_edge(node, command_count + dest, &mut adjacency, &mut indegree);
                    }
                }
                for name in t
                    .pre_bus
                    .bus_reads
                    .iter()
                    .chain(t.post_bus.bus_reads.iter())
                {
                    if let Some(&src) = bus_index.get(name) {
                        add_edge(command_count + src, node, &mut adjacency, &mut indegree);
                    }
                }
            }
        }
    }
    for (b, bus) in buses.iter().enumerate() {
        let node = command_count + bus_index[&bus.name];
        let template = &bus_templates[b];
        if bus.name != "master" {
            let dest = bus.route.as_deref().unwrap_or("master");
            if let Some(&d) = bus_index.get(dest) {
                add_edge(node, command_count + d, &mut adjacency, &mut indegree);
            }
        }
        for target in &template.post_bus.send_targets {
            if let Some(&d) = bus_index.get(target) {
                add_edge(node, command_count + d, &mut adjacency, &mut indegree);
            }
        }
        for name in &template.post_bus.bus_reads {
            if let Some(&s) = bus_index.get(name) {
                add_edge(command_count + s, node, &mut adjacency, &mut indegree);
            }
        }
    }

    // Kahn's topological sort grouped into parallel waves: every node in a wave
    // is independent of every other node in the same wave, so waves execute in
    // parallel and accumulate into `bus_buffers` in deterministic source order.
    let mut waves: Vec<Vec<usize>> = Vec::new();
    let mut current: Vec<usize> = (0..node_count)
        .filter(|&node| indegree[node] == 0)
        .collect();
    let mut visited = 0usize;
    while !current.is_empty() {
        visited += current.len();
        let mut next_wave = Vec::new();
        for &node in &current {
            for &next in &adjacency[node] {
                indegree[next] -= 1;
                if indegree[next] == 0 {
                    next_wave.push(next);
                }
            }
        }
        next_wave.sort_unstable();
        waves.push(std::mem::replace(&mut current, next_wave));
    }
    if visited != node_count {
        let bad = (0..node_count)
            .find(|&node| indegree[node] > 0)
            .unwrap_or(0);
        let (name, line) = if bad >= command_count {
            let b = bad - command_count;
            let line = bus_def[b].map(|def| buses[def].line);
            (bus_names[b].clone(), line)
        } else {
            let (p, c) = command_refs[bad];
            (
                patterns[p].commands[c].route.clone(),
                Some(patterns[p].commands[c].line),
            )
        };
        let message = format!("cyclic bus routing involving '@{}'", name);
        return Err(match line {
            Some(line) => Error::at(line, message),
            None => Error::new(message),
        });
    }

    let mut bus_buffers: Vec<Vec<Frame>> = vec![Vec::new(); bus_names.len()];
    let mut bus_active: Vec<usize> = vec![0; bus_names.len()];
    let max_workers = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);

    for wave in &waves {
        let eval_node = |node: usize| -> Result<Option<CommandOutput>> {
            if node < command_count {
                let (p, c) = command_refs[node];
                Ok(Some(render_command(
                    &patterns[p],
                    c,
                    sr,
                    starts[p],
                    &bus_buffers,
                    &bus_index,
                )?))
            } else {
                let b = node - command_count;
                let Some(def) = bus_def[b] else {
                    return Ok(None);
                };
                let template = &bus_templates[def];
                let max_read = template
                    .post_bus
                    .bus_reads
                    .iter()
                    .filter_map(|name| bus_index.get(name))
                    .map(|&index| bus_active[index])
                    .max()
                    .unwrap_or(0);
                let active_end = bus_active[b].max(max_read);
                Ok(Some(render_bus(
                    template,
                    &bus_buffers[b],
                    active_end,
                    sr,
                    &bus_buffers,
                    &bus_index,
                )?))
            }
        };

        let workers = max_workers.min(wave.len());
        let results: Vec<Option<CommandOutput>> = if workers <= 1 {
            wave.iter()
                .map(|&node| eval_node(node))
                .collect::<Result<Vec<_>>>()?
        } else {
            use std::sync::atomic::{AtomicUsize, Ordering};
            let next = AtomicUsize::new(0);
            let batches = std::thread::scope(|scope| {
                let handles: Vec<_> = (0..workers)
                    .map(|_| {
                        scope.spawn(|| -> Result<Vec<(usize, Option<CommandOutput>)>> {
                            let mut local = Vec::new();
                            loop {
                                let slot = next.fetch_add(1, Ordering::Relaxed);
                                if slot >= wave.len() {
                                    break;
                                }
                                local.push((slot, eval_node(wave[slot])?));
                            }
                            Ok(local)
                        })
                    })
                    .collect();
                handles
                    .into_iter()
                    .map(|handle| handle.join().expect("bus wave worker panicked"))
                    .collect::<Result<Vec<_>>>()
            })?;
            let mut ordered: Vec<Option<CommandOutput>> =
                (0..wave.len()).map(|_| None).collect();
            for batch in batches {
                for (slot, output) in batch {
                    ordered[slot] = output;
                }
            }
            ordered
        };

        for (&node, output) in wave.iter().zip(results) {
            let Some(output) = output else {
                continue;
            };
            if node < command_count {
                let (p, c) = command_refs[node];
                let meta = &patterns[p].commands[c];
                let start = starts[p];
                if let Some(&dest) = bus_index.get(&meta.route) {
                    add_into(&mut bus_buffers[dest], start, &output.buffer);
                    bus_active[dest] = bus_active[dest].max(start + output.buffer.len());
                }
                for (target, gain) in &meta.sends {
                    if let Some(&dest) = bus_index.get(target) {
                        add_scaled_into(&mut bus_buffers[dest], start, &output.buffer, *gain);
                        bus_active[dest] = bus_active[dest].max(start + output.buffer.len());
                    }
                }
                for (target, send) in &output.sends {
                    if let Some(&dest) = bus_index.get(target) {
                        add_into(&mut bus_buffers[dest], start, send);
                        bus_active[dest] = bus_active[dest].max(start + send.len());
                    }
                }
            } else {
                let b = node - command_count;
                let Some(def) = bus_def[b] else {
                    continue;
                };
                if output.buffer.is_empty() && output.sends.is_empty() {
                    continue;
                }
                if bus_names[b] != "master" {
                    let dest = buses[def].route.as_deref().unwrap_or("master");
                    if let Some(&d) = bus_index.get(dest) {
                        add_into(&mut bus_buffers[d], 0, &output.buffer);
                        bus_active[d] = bus_active[d].max(output.buffer.len());
                    }
                }
                let reached = output.buffer.len();
                bus_buffers[b] = output.buffer;
                bus_active[b] = reached;
                for (target, send) in &output.sends {
                    if let Some(&d) = bus_index.get(target) {
                        add_into(&mut bus_buffers[d], 0, send);
                        bus_active[d] = bus_active[d].max(send.len());
                    }
                }
            }
        }
    }

    // The final mix is `@master`'s output.
    let mut mix = std::mem::take(&mut bus_buffers[0]);
    let master_active = bus_active[0];
    if mix.len() < master_active {
        mix.resize(master_active, [0.0; 2]);
    }
    let last_audible = mix
        .iter()
        .rposition(|frame| frame[0].abs() > 1e-5 || frame[1].abs() > 1e-5)
        .map(|index| index + 1)
        .unwrap_or(0);
    mix.truncate(master_active.max(last_audible).min(mix.len()));

    for (index, frame) in mix.iter().enumerate() {
        for (channel, sample) in frame.iter().enumerate() {
            if !sample.is_finite() || *sample < -1.0 || *sample > 1.0 {
                return Err(Error::new(format!(
                    "mix sample {} channel {} is out of range ({})",
                    index, channel, sample
                )));
            }
        }
    }

    let mut samples = Vec::with_capacity(mix.len() * channels as usize);
    for frame in &mix {
        if channels == 2 {
            samples.push(frame[0]);
            samples.push(frame[1]);
        } else {
            samples.push(0.5 * (frame[0] + frame[1]));
        }
    }
    Ok(Render {
        samples,
        sample_rate,
        channels,
    })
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

    /// Render, defaulting to mono so frame-count assertions stay simple. Tests
    /// that specifically exercise stereo use `render` directly.
    fn render_ok(source: &str) -> Render {
        let has_channels = source
            .split_whitespace()
            .any(|token| token.starts_with("ch="));
        if has_channels {
            render(source).unwrap()
        } else {
            render(&format!("ch=1\n{source}")).unwrap()
        }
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
        let render = render("bpm=120 step=1b\n\n&0: 01234567\n: sine pitch=C4+&0\n").unwrap();
        assert_eq!(render.sample_rate, 48000);
        assert_eq!(render.channels, 2);
        // Interleaved `[L, R]` samples: 4 seconds of 48 kHz stereo.
        assert_eq!(render.samples.len(), 384_000);
        assert_eq!(render.samples[0], 0.0);
        // `: sine` writes the same value to both channels.
        assert_eq!(render.samples[0], render.samples[1]);
    }

    #[test]
    fn slot_free_command_is_one_step() {
        let render = render_ok("bpm=120 step=1b\n: sine\n");
        assert_eq!(render.samples.len(), 24_000);
    }

    #[test]
    fn step_is_absolute_and_sequence_backed() {
        // Two notes, steps 1 and 2 beats at 120 bpm = 0.5 s and 1 s.
        let render = render_ok("bpm=120 sr=8\n&s: 12\n: sine step=&s*1b amp=0.5\n");
        // 1.5 s of logical time = 12 samples at 8 Hz.
        assert_eq!(render.samples.len(), 12);
    }

    #[test]
    fn dur_defaults_dynamically_to_step() {
        let plain = render_ok("bpm=120 step=1b sr=8\n&0: 0123\n: sine pitch=C4+&0 amp=0.5\n");
        let explicit =
            render_ok("bpm=120 step=1b sr=8\n&0: 0123\n: sine pitch=C4+&0 dur=$step amp=0.5\n");
        assert_eq!(plain.samples, explicit.samples);
        assert_eq!(plain.samples.len(), 16);
    }

    #[test]
    fn dur_is_absolute_not_onset_spacing() {
        // Two notes at 0.5 s steps, each released after 0.25 s. The pattern is
        // still 1 s of logical time (8 samples at 8 Hz).
        let render =
            render_ok("bpm=120 step=1b sr=8\n&0: 01\n: sine pitch=C4+&0 dur=0.25s amp=0.5\n");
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
        let render = render_ok("bpm=120 sr=8\n&s: 123\n: sine step=&s*1b amp=0.5\n");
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
        let untied = render_ok("bpm=120 step=1b sr=8\n&0: 012\n: sine pitch=C4+&0 amp=0.5\n");
        let tied = render_ok(
            "bpm=120 step=1b sr=8\n&0: 012\n&t: 011\n: sine pitch=C4+&0 tie=&t amp=0.5\n",
        );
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
        let err = render("bpm=120 step=1b sr=8\n&0: .1\n&t: 11\n: sine pitch=C4+&0 tie=&t\n")
            .unwrap_err();
        assert!(err.message.contains("tied"), "{}", err.message);
    }

    #[test]
    fn tie_uses_base36_truthiness_and_rejects_dot() {
        // Only `0` is false; `a` and `1` are true.
        assert!(
            render("bpm=120 step=1b sr=8\n&0: 01\n&t: 0a\n: sine pitch=C4+&0 tie=&t\n").is_ok()
        );
        assert!(render("bpm=120 step=1b sr=8\n: sine tie=.\n").is_err());
    }

    #[test]
    fn tied_rest_holds_the_preceding_pitch() {
        let held = render_ok(
            "bpm=120 step=1b sr=8\n&0: 0.2\n&t: 011\n: sine pitch=C4+&0 tie=&t amp=0.5\n",
        );
        let explicit = render_ok(
            "bpm=120 step=1b sr=8\n&0: 002\n&t: 011\n: sine pitch=C4+&0 tie=&t amp=0.5\n",
        );
        assert_eq!(held.samples, explicit.samples);
    }

    #[test]
    fn tie_group_releases_at_the_final_note() {
        // Earlier tied durations are ignored: a 35-beat first duration does not
        // lengthen the voice, which releases 1 beat after the final onset
        // (1.5 s at 8 Hz = 12 samples).
        let render = render_ok(
            "bpm=120 step=1b sr=8\n&0: 012\n&t: 011\n&d: z11\n: sine pitch=C4+&0 tie=&t dur=1b*&d amp=0.5\n",
        );
        assert_eq!(render.samples.len(), 12);
    }

    #[test]
    fn untied_rest_leaves_older_voices_untouched() {
        // Voice one releases at 1 s; the rest at 0.5 s must not stop it, and the
        // following untied note starts its own voice.
        let render = render_ok(
            "bpm=120 step=1b sr=8\n&0: 0.1\n&t: 00\n: sine pitch=C4+&0 tie=&t dur=1s amp=0.5\n",
        );
        assert_eq!(render.samples.len(), 16);
        assert!(render.samples[4..8].iter().any(|&s| s != 0.0));
    }

    #[test]
    fn overlapping_voices_extend_the_buffer() {
        // Two untied notes, each with a 1 s duration, 0.5 s apart: the second
        // voice releases at 1.5 s (12 samples at 8 Hz).
        let render = render_ok("bpm=120 step=1b sr=8\n&0: 01\n: sine pitch=C4+&0 dur=1s amp=0.5\n");
        assert_eq!(render.samples.len(), 12);
    }

    // --- Envelopes ---

    #[test]
    fn envelope_release_extends_the_pattern_buffer() {
        let render = render_ok(
            "bpm=120 step=1b sr=8\n~env: adsr attack=0s:lin decay=0s:lin sustain=1 release=0.5s:lin\n: sine pitch=C4 dur=0.25s amp=~env\n",
        );
        // Logical end 0.5 s (4 samples); release tail to 0.75 s (6 samples).
        assert_eq!(render.samples.len(), 6);
    }

    /// A one-command score whose `env` declaration uses `params`.
    fn env_score(constructor: &str, params: &str) -> String {
        format!("bpm=120 step=1b sr=8\n~env: {constructor} {params}\n: sine pitch=C4 amp=~env\n")
    }

    #[test]
    fn env_accepts_all_fourteen_valid_combinations() {
        let valid = [
            // One-shot.
            "decay=0.1s",
            "attack=0.1s decay=0.1s",
            "hold=0.1s decay=0.1s",
            "attack=0.1s hold=0.1s decay=0.1s",
            // Gated decay+sustain.
            "decay=0.1s sustain=0.5",
            "attack=0.1s decay=0.1s sustain=0.5",
            "hold=0.1s decay=0.1s sustain=0.5",
            "attack=0.1s hold=0.1s decay=0.1s sustain=0.5",
            "decay=0.1s sustain=0.5 release=0.1s",
            "attack=0.1s decay=0.1s sustain=0.5 release=0.1s",
            "hold=0.1s decay=0.1s sustain=0.5 release=0.1s",
            "attack=0.1s hold=0.1s decay=0.1s sustain=0.5 release=0.1s",
            // Gated attack-release.
            "release=0.1s",
            "attack=0.1s release=0.1s",
        ];
        assert_eq!(valid.len(), 14);
        for params in valid {
            assert!(render(&env_score("env", params)).is_ok(), "env {params}");
        }
        // The `adsr` alias accepts the same declarations, including `ADS` and
        // a full `AHDSR`.
        assert!(render(&env_score("adsr", "decay=0.1s")).is_ok());
        assert!(render(&env_score(
            "adsr",
            "attack=0.1s hold=0.05s decay=0.1s sustain=0.5 release=0.2s"
        ))
        .is_ok());
    }

    #[test]
    fn env_rejects_all_eighteen_invalid_combinations() {
        let invalid = [
            ("", "env requires at least one parameter"),
            ("hold=0.1s", "env parameter 'hold' requires 'decay'"),
            (
                "attack=0.1s hold=0.1s",
                "env parameter 'hold' requires 'decay'",
            ),
            (
                "hold=0.1s release=0.1s",
                "env parameter 'hold' requires 'decay'",
            ),
            (
                "attack=0.1s hold=0.1s release=0.1s",
                "env parameter 'hold' requires 'decay'",
            ),
            (
                "hold=0.1s sustain=0.5",
                "env parameter 'hold' requires 'decay'",
            ),
            (
                "attack=0.1s hold=0.1s sustain=0.5",
                "env parameter 'hold' requires 'decay'",
            ),
            (
                "hold=0.1s sustain=0.5 release=0.1s",
                "env parameter 'hold' requires 'decay'",
            ),
            (
                "attack=0.1s hold=0.1s sustain=0.5 release=0.1s",
                "env parameter 'hold' requires 'decay'",
            ),
            ("sustain=0.5", "env parameter 'sustain' requires 'decay'"),
            (
                "attack=0.1s sustain=0.5",
                "env parameter 'sustain' requires 'decay'",
            ),
            (
                "sustain=0.5 release=0.1s",
                "env parameter 'sustain' requires 'decay'",
            ),
            (
                "attack=0.1s sustain=0.5 release=0.1s",
                "env parameter 'sustain' requires 'decay'",
            ),
            (
                "decay=0.1s release=0.1s",
                "env with 'decay' and 'release' requires 'sustain'",
            ),
            (
                "attack=0.1s decay=0.1s release=0.1s",
                "env with 'decay' and 'release' requires 'sustain'",
            ),
            (
                "hold=0.1s decay=0.1s release=0.1s",
                "env with 'decay' and 'release' requires 'sustain'",
            ),
            (
                "attack=0.1s hold=0.1s decay=0.1s release=0.1s",
                "env with 'decay' and 'release' requires 'sustain'",
            ),
            (
                "attack=0.1s",
                "env with 'attack' requires 'decay' or 'release'",
            ),
        ];
        assert_eq!(invalid.len(), 18);
        for (params, expected) in invalid {
            let err = render(&env_score("env", params)).unwrap_err();
            assert_eq!(err.line, Some(2), "{params}");
            assert_eq!(err.message, expected, "{params}");
        }
    }

    #[test]
    fn env_parameter_errors_are_reported_at_the_declaration() {
        // `hold` rejects any curve modifier.
        for params in ["hold=0.1s:lin decay=0.1s", "hold=0.1s:exp decay=0.1s"] {
            let err = render(&env_score("env", params)).unwrap_err();
            assert_eq!(err.line, Some(2), "{params}");
            assert!(
                err.message.contains("does not accept a curve modifier"),
                "{params}: {}",
                err.message
            );
        }
        for (params, expected) in [
            (
                "attack=0.1s attack=0.2s decay=0.1s",
                "duplicate env parameter 'attack'",
            ),
            (
                "decay=0.1s sustain=0.5 sustain=0.4",
                "duplicate env parameter 'sustain'",
            ),
            ("nope=1", "unknown env parameter 'nope'"),
        ] {
            let err = render(&env_score("env", params)).unwrap_err();
            assert_eq!(err.line, Some(2), "{params}");
            assert_eq!(err.message, expected, "{params}");
        }
        // A token without `=` is malformed.
        let err = render(&env_score("env", "decay")).unwrap_err();
        assert_eq!(err.line, Some(2));
        assert!(
            err.message.contains("expected NAME=VALUE"),
            "{}",
            err.message
        );
    }

    #[test]
    fn env_durations_and_sustain_are_checked() {
        // Negative, unitless, rest, slot, and division-by-zero values fail.
        for params in [
            "decay=-0.1s",
            "decay=1",
            "decay=.",
            "decay=&0",
            "hold=&0 decay=0.1s",
            "sustain=1/0",
        ] {
            assert!(render(&env_score("env", params)).is_err(), "{params}");
        }
    }

    #[test]
    fn env_declarations_expand_variables() {
        let per_param = render_ok(
            "bpm=120 step=1b sr=8\n~env: env decay=$d sustain=$s release=$r\n: sine pitch=C4 d=0.1s s=0.5 r=0.2s amp=~env\n",
        );
        let whole = render_ok(
            "bpm=120 step=1b sr=8\n~env: env $d sustain=0.5 release=0.2s\n: sine pitch=C4 d=decay=0.1s amp=~env\n",
        );
        let literal = render_ok(
            "bpm=120 step=1b sr=8\n~env: env decay=0.1s sustain=0.5 release=0.2s\n: sine pitch=C4 amp=~env\n",
        );
        assert_eq!(per_param.samples, literal.samples);
        assert_eq!(whole.samples, literal.samples);
    }

    #[test]
    fn env_signal_misuse_is_reported() {
        // Slide syntax on an env is an envelope/slide mix-up.
        for target in ["~e<C4", "~e>C4"] {
            let err = render(&format!(
                "bpm=120 step=1b sr=8\n~e: env decay=0.1s\n: sine pitch={target} amp=0.5\n"
            ))
            .unwrap_err();
            assert!(
                err.message.contains("envelope, not a slide"),
                "{target}: {}",
                err.message
            );
        }
        // Post-bus use in an instrument block is forbidden.
        assert!(render(
            "bpm=120 step=1b sr=8000\n~e: env decay=0.1s\nblk:\nosc\nbus\ngain level=~e\n\n: blk pitch=C4 amp=0.5\n"
        )
        .is_err());
    }

    #[test]
    fn envelope_curves_and_scaling() {
        let render = render_ok(
            "bpm=120 step=1b sr=8\n~env: adsr attack=0.5s:exp decay=0s:lin sustain=1 release=0.5s:exp\n: sine pitch=C4 amp=~env*0.5\n",
        );
        assert_eq!(render.samples.len(), 8);
    }

    #[test]
    fn envelope_scalar_amplitude_is_multiplicative() {
        let full = render_ok(
            "bpm=120 step=1b sr=8\n~env: adsr attack=0s:lin decay=0s:lin sustain=1 release=0s:lin\n: sine pitch=C4 amp=~env\n",
        );
        let scaled = render_ok(
            "bpm=120 step=1b sr=8\n~env: adsr attack=0s:lin decay=0s:lin sustain=1 release=0s:lin\n: sine pitch=C4 amp=~env*0.5\n",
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
            "bpm=120 step=1b sr=8\n~env: adsr attack=0.5s:lin decay=0s:lin sustain=1 release=0s:lin\n&0: 01\n: sine pitch=C4+&0 amp=~env\n",
        );
        assert_eq!(render.samples.len(), 8);
    }

    // --- Slides ---

    #[test]
    fn first_note_resolves_a_slide_target_directly() {
        let render = render_ok(
            "bpm=120 step=1b sr=8\n~s: slide dur=0.25s:lin\n: sine pitch=~s<C4 amp=0.5\n",
        );
        let plain = render_ok("bpm=120 step=1b sr=8\n: sine pitch=C4 amp=0.5\n");
        assert_eq!(render.samples, plain.samples);
    }

    #[test]
    fn arriving_slide_reaches_the_target_at_its_onset() {
        let slid = render_ok(
            "bpm=120 step=1b sr=8\n~s: slide dur=0.25s:lin\n&0: 05\n&t: 01\n: sine pitch=~s<C4+&0 tie=&t amp=0.5\n",
        );
        assert_eq!(slid.samples.len(), 8);
    }

    #[test]
    fn arriving_slide_must_fit_before_its_onset() {
        // A 1 s slide cannot fit in a 0.5 s step.
        let err = render(
            "bpm=120 step=1b sr=8\n~s: slide dur=1s:lin\n&0: 05\n&t: 01\n: sine pitch=~s<C4+&0 tie=&t amp=0.5\n",
        )
        .unwrap_err();
        assert!(err.message.contains("arriving"), "{}", err.message);
    }

    #[test]
    fn departing_slide_starts_at_its_onset() {
        let slid = render_ok(
            "bpm=120 step=1b sr=8\n~s: slide dur=0.25s:lin\n&0: 05\n&t: 01\n: sine pitch=~s>C4+&0 tie=&t amp=0.5\n",
        );
        assert_eq!(slid.samples.len(), 8);
    }

    #[test]
    fn departing_slide_cannot_cross_the_next_onset() {
        let err = render(
            "bpm=120 step=1b sr=8\n~s: slide dur=1s:lin\n&0: 050\n&t: 011\n: sine pitch=~s>C4+&0 tie=&t amp=0.5\n",
        )
        .unwrap_err();
        assert!(err.message.contains("departing"), "{}", err.message);
    }

    #[test]
    fn compound_slide_targets_are_accepted() {
        assert!(render(
            "bpm=120 step=1b sr=8\n~s: slide dur=0.25s:lin\n&0: 05\n&t: 01\n&g: 11\n: sine pitch=~s<(&g+&0) tie=&t amp=0.5\n"
        )
        .is_ok());
    }

    #[test]
    fn slide_signals_work_for_amp() {
        assert!(render(
            "bpm=120 step=1b sr=8\n~s: slide dur=0.25s:lin\n&0: z0\n&t: 01\n: sine amp=~s>0.5 tie=&t\n"
        )
        .is_ok());
    }

    // --- Signal namespace ---

    #[test]
    fn signals_slots_and_variables_share_spellings() {
        let render = render_ok(
            "bpm=120 step=1b sr=8\n&env: 0123\n~env2: adsr attack=0s:lin decay=0s:lin sustain=1 release=0s:lin\nx=2\n: sine pitch=C4+&env transpose=$x amp=~env2\n",
        );
        assert_eq!(render.samples.len(), 16);
    }

    #[test]
    fn undefined_signals_are_reported() {
        let err = render("bpm=120 step=1b sr=8\n: sine amp=~missing\n").unwrap_err();
        assert!(err.message.contains("undefined signal"), "{}", err.message);
    }

    #[test]
    fn envelope_and_slide_constructors_are_not_interchangeable() {
        assert!(render(
            "bpm=120 step=1b sr=8\n~env: adsr attack=0s:lin decay=0s:lin sustain=1 release=0s:lin\n: sine pitch=~env<C4 amp=0.5\n"
        )
        .is_err());
        assert!(render("bpm=120 step=1b sr=8\n~s: slide dur=0.1s:lin\n: sine amp=~s\n").is_err());
    }

    #[test]
    fn signal_declarations_are_dynamically_scoped() {
        // The envelope attack references a command-local variable.
        let render = render_ok(
            "bpm=120 step=1b sr=8\n~env: adsr attack=$a decay=0s:lin sustain=1 release=0s:lin\n: sine pitch=C4 a=0.25s amp=~env\n",
        );
        assert_eq!(render.samples.len(), 4);
    }

    // --- Pattern fill and tails ---

    #[test]
    fn pattern_duration_is_the_maximum_command_duration() {
        let render = render_ok(
            "bpm=120 step=1b sr=8\n&0: 0123\n&1: 01\n: sine pitch=C4+&0 amp=0.2\n: sine pitch=C4+&1 amp=0.2\n\n: sine pitch=C4 amp=0.1\n",
        );
        assert_eq!(render.samples.len(), 20);
    }

    #[test]
    fn fill_stops_at_the_logical_end_not_the_tail() {
        // A one-step line fills to the four-step pattern end; its envelope tail
        // must not cause extra fill notes.
        let render = render_ok(
            "bpm=120 step=1b sr=8\n~env: adsr attack=0s:lin decay=0s:lin sustain=0.5 release=0.25s:lin\n&0: 0123\n: sine pitch=C4+&0 amp=0.1\n: sine pitch=C3 amp=~env\n",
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
            "bpm=120 step=1b sr=8\n&0: 0123\n: sine pitch=C4+&0 amp=0.25\n: sine pitch=G3 amp=0.25\n",
        );
        let explicit = render_ok(
            "bpm=120 step=1b sr=8\n&0: 0123\n&1: 0000\n: sine pitch=C4+&0 amp=0.25\n: sine pitch=G3+&1 amp=0.25\n",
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
            "bpm=120 step=1b sr=8\nx=7\n&x: 0123\n: sine pitch=C4+&x transpose=$x amp=0.5\n",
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
    fn dotted_variable_and_slot_names_work() {
        let dotted = render_ok(
            "bpm=120 step=1b sr=8\no2.wave=3\n&mel.ody: 0123\n: sine pitch=C4+&mel.ody transpose=$o2.wave amp=0.5\n",
        );
        let flat = render_ok(
            "bpm=120 step=1b sr=8\no2wave=3\n&melody: 0123\n: sine pitch=C4+&melody transpose=$o2wave amp=0.5\n",
        );
        assert_eq!(dotted.samples, flat.samples);
    }

    #[test]
    fn subtraction_does_not_swallow_a_preceding_identifier() {
        // `$x-12` is `($x) - 12`, not an undefined dotted name `x-12`.
        let subtract = render_ok("x=60\n: sine pitch=C4 transpose=$x-12 amp=0.5\n");
        let literal = render_ok(": sine pitch=C4 transpose=48 amp=0.5\n");
        assert_eq!(subtract.samples, literal.samples);
    }

    #[test]
    fn braced_expansion_matches_plain_expansion() {
        let braced = render_ok("x=5\n: sine pitch=C4 transpose=${x} amp=0.5\n");
        let plain = render_ok("x=5\n: sine pitch=C4 transpose=$x amp=0.5\n");
        assert_eq!(braced.samples, plain.samples);
    }

    #[test]
    fn braced_defaults_apply_only_when_unbound_and_stay_lazy() {
        // Unbound: the default is used.
        let defaulted = render_ok(": sine pitch=C4 transpose=${missing=3} amp=0.5\n");
        let literal = render_ok(": sine pitch=C4 transpose=3 amp=0.5\n");
        assert_eq!(defaulted.samples, literal.samples);
        // Bound: the default is not evaluated, so an undefined reference in it
        // is harmless.
        let bound = render_ok("x=5\n: sine pitch=C4 transpose=${x=$undefined} amp=0.5\n");
        let literal5 = render_ok(": sine pitch=C4 transpose=5 amp=0.5\n");
        assert_eq!(bound.samples, literal5.samples);
    }

    #[test]
    fn braced_defaults_nest() {
        let nested = render_ok(": sine pitch=C4 transpose=${a=${b=7}} amp=0.5\n");
        let literal = render_ok(": sine pitch=C4 transpose=7 amp=0.5\n");
        assert_eq!(nested.samples, literal.samples);
    }

    #[test]
    fn malformed_braced_expansions_are_reported() {
        for source in [
            ": sine pitch=C4 transpose=${} amp=0.5\n",
            ": sine pitch=C4 transpose=${=1} amp=0.5\n",
            ": sine pitch=C4 transpose=${a=} amp=0.5\n",
            ": sine pitch=C4 transpose=${a amp=0.5\n",
        ] {
            assert!(render(source).is_err(), "source {source:?}");
        }
    }

    #[test]
    fn lfo_signals_render_and_validate_arguments() {
        let sine = render_ok(
            "bpm=120 sr=8000\n~lfo1: lfo shape=sine rate=2hz\n: sine pitch=C4 amp=0.5 transpose=~lfo1\n",
        );
        assert!(sine.samples.iter().all(|s| s.is_finite() && s.abs() <= 1.0));
        // `period` in beats and milliseconds both work.
        assert!(render("~l: lfo shape=tri period=1/2b\n: sine amp=0.5 transpose=~l\n").is_ok());
        assert!(render("~l: lfo shape=saw period=10ms\n: sine amp=0.5 transpose=~l\n").is_ok());
        // Exactly one of rate/period.
        assert!(render("~l: lfo shape=sine rate=2 period=1b\n: sine transpose=~l\n").is_err());
        assert!(render("~l: lfo shape=sine\n: sine transpose=~l\n").is_err());
        // Unknown/duplicate parameters, unknown shape, non-positive rate.
        assert!(render("~l: lfo shape=wibble rate=1\n: sine transpose=~l\n").is_err());
        assert!(render("~l: lfo shape=sine rate=1 nope=2\n: sine transpose=~l\n").is_err());
        assert!(render("~l: lfo shape=sine rate=1 rate=2\n: sine transpose=~l\n").is_err());
        assert!(render("~l: lfo shape=sine rate=0\n: sine transpose=~l\n").is_err());
        // Slots and signals are rejected inside lfo arguments.
        assert!(render("&r: 1\n~l: lfo shape=sine rate=&r\n: sine transpose=~l\n").is_err());
        assert!(render("~l: lfo shape=sine rate=~other\n: sine transpose=~l\n").is_err());
        // Slide syntax on an lfo is a compile error.
        assert!(render("~l: lfo shape=sine rate=1\n: sine transpose=~l<C4\n").is_err());
    }

    #[test]
    fn an_lfo_in_amp_does_not_extend_voice_lifetime() {
        // The command duration is a single step, so the rendered buffer is
        // exactly one step long even though the amp is an infinite LFO.
        let render = render_ok(
            "bpm=120 step=1b sr=8000\n~l: lfo shape=sine rate=1\n: sine pitch=C4 amp=~l\n",
        );
        assert_eq!(render.samples.len(), 4000);
    }

    #[test]
    fn free_lfo_is_continuous_across_patterns_and_resets_at_selection() {
        // Two sequential selected patterns with a free LFO: the second pattern's
        // first sample continues the LFO phase from the first pattern's length.
        let continuous = render_ok(
            "bpm=120 step=1b sr=8\n~l: lfo shape=saw rate=1 sync=free\n: sine pitch=C4 amp=0.5 transpose=~l\n\n: sine pitch=C4 amp=0.5 transpose=~l\n",
        );
        // A key-synced LFO restarts in the second pattern, so the two differ.
        let keyed = render_ok(
            "bpm=120 step=1b sr=8\n~l: lfo shape=saw rate=1 sync=key\n: sine pitch=C4 amp=0.5 transpose=~l\n\n: sine pitch=C4 amp=0.5 transpose=~l\n",
        );
        assert_ne!(continuous.samples, keyed.samples);
    }

    #[test]
    fn voice_blocks_match_the_builtin_sine() {
        // A one-oscillator block that applies `$amp` is sample-identical to
        // `: sine`.
        let block = render_ok(
            "bpm=120 step=1b sr=8000\nblk:\nosc wave=sine pitch=$pitch\ngain level=$amp\n\n: blk pitch=C4 amp=0.5\n",
        );
        let sine = render_ok("bpm=120 step=1b sr=8000\n: sine pitch=C4 amp=0.5\n");
        assert_eq!(block.samples.len(), sine.samples.len());
        // Numerically equal up to phase-wrapping round-off.
        for (a, b) in block.samples.iter().zip(sine.samples.iter()) {
            assert!((a - b).abs() < 1e-9, "{a} vs {b}");
        }
    }

    #[test]
    fn block_stack_and_scope_errors_are_reported() {
        // `dup` on an empty stack underflows during lazy compilation.
        let err = render("blk:\ndup\n\n: blk\n").unwrap_err();
        assert!(err.message.contains("underflow"), "{}", err.message);
        // Two signals left on the stack at the end is not a voice block.
        let err = render("blk:\nosc\nosc\n\n: blk\n").unwrap_err();
        assert!(err.message.contains("one signal"), "{}", err.message);
        // Direct recursion is rejected with a call chain.
        let err = render("a:\nb\n\nb:\na\n\n: a\n").unwrap_err();
        assert!(err.message.contains("recursive"), "{}", err.message);
        // An unknown word inside a block is reported at invocation.
        let err = render("blk:\nwibble\n\n: blk\n").unwrap_err();
        assert!(err.message.contains("unknown block word"));
    }

    #[test]
    fn post_bus_rejects_slots_and_voice_bindings() {
        assert!(render("blk:\nosc\nbus\ngain level=$pitch\n\n: blk\n").is_err());
        assert!(render("&x: 1\nblk:\nosc\nbus\ngain level=&x\n\n: blk\n").is_err());
        // An LFO is allowed after bus.
        assert!(render(
            "~l: lfo shape=sine rate=1\nblk:\nosc\nbus\npan pos=~l\n\n: blk pitch=C4 amp=0.3\n"
        )
        .is_ok());
    }

    #[test]
    fn bus_unison_makes_true_stereo_and_stays_bounded() {
        let unity = render(
            "bpm=120 step=1b sr=8000 ch=2\nblk:\nosc wave=saw pitch=$pitch\ngain level=$amp\nbus unison=1 spread=0\n\n: blk pitch=C4 amp=0.5\n",
        )
        .unwrap();
        // `unison=1, spread=0` is exact unity and identical channels.
        for frame in unity.samples.chunks(2) {
            assert_eq!(frame[0], frame[1]);
        }

        let wide = render(
            "bpm=120 step=1b sr=8000 ch=2\nblk:\nosc wave=saw pitch=$pitch\ngain level=$amp\nbus unison=2 detune=0.5 spread=1\n\n: blk pitch=C4 amp=0.5\n",
        )
        .unwrap();
        assert!(wide.samples.chunks(2).any(|frame| frame[0] != frame[1]));
        assert!(wide
            .samples
            .iter()
            .all(|s| s.is_finite() && (-1.0..=1.0).contains(s)));
    }

    #[test]
    fn block_filters_and_effects_render_finite_stereo() {
        let render = render(
            "bpm=120 step=1b sr=8000 ch=2\nblk:\nosc wave=sine pitch=$pitch\ndup\nosc wave=saw pitch=$pitch fm=1.5\nmix balance=0.4\nfilter type=lp24 freq=900 q=3 drive=0.2 track=0.5\ngain level=$amp\nbus\ndistort type=soft drive=0.4 cutoff=5000 level=0.7\neq freq=800 gain=-3 tone=0.2\npan pos=-0.5\ndelay type=cross time=1/8b feedback=0.2 mix=0.3\nchorus voices=2 delay=10ms depth=0.3 rate=0.5 level=0.2\n\n: blk pitch=C4 amp=0.2\n",
        )
        .unwrap();
        assert!(render
            .samples
            .iter()
            .all(|s| s.is_finite() && s.abs() <= 1.0));
        assert!(render.samples.iter().any(|s| *s != 0.0));
    }

    #[test]
    fn block_calls_block_with_local_arguments() {
        // The helper block is inlined against the caller's stack and scope.
        let nested = render_ok(
            "bpm=120 step=1b sr=8000\nhelper:\ngain level=$v\n\nblk:\nosc wave=sine pitch=$pitch\nhelper v=$amp\n\n: blk pitch=C4 amp=0.5\n",
        );
        let flat = render_ok(
            "bpm=120 step=1b sr=8000\nblk:\nosc wave=sine pitch=$pitch\ngain level=$amp\n\n: blk pitch=C4 amp=0.5\n",
        );
        assert_eq!(nested.samples, flat.samples);
    }

    #[test]
    fn short_plucks_into_long_delays_ring_out_and_terminate() {
        let render = render(
            "bpm=120 step=1b sr=8000 ch=1\nblk:\nosc wave=sine pitch=$pitch\ngain level=$amp\nbus tail=2s\ndelay type=stereo time=500ms feedback=0.5 mix=1.0\n\n: blk pitch=C4 dur=50ms amp=0.5\n",
        )
        .unwrap();
        // The 50 ms pluck ends at sample 400; the 500 ms delay echo appears at
        // sample 4400 and must not be cut off by the silence detector.
        assert!(render.samples.len() > 4400, "len {}", render.samples.len());
        assert!(
            render.samples[4390..4500].iter().any(|s| s.abs() > 1e-3),
            "the delayed echo was cut off"
        );
        // The buffer is trimmed after the echoes die out, well before the 2 s
        // tail ceiling.
        assert!(render.samples.len() < 20_000);
    }

    #[test]
    fn a_bus_tail_rings_into_a_following_pattern() {
        let render = render(
            "bpm=120 step=1b sr=8000 ch=1\nblk:\nosc wave=sine pitch=$pitch\ngain level=$amp\nbus tail=1s\ndelay type=stereo time=250ms feedback=0.6 mix=1.0\n\n: blk pitch=C4 dur=50ms amp=0.5\n\n: sine pitch=G4 amp=0.5\n",
        )
        .unwrap();
        // The second 0.5 s pattern starts at sample 4000; the first pattern's
        // delayed echo (250 ms, then repeats) overlaps into it.
        assert!(render.samples.len() > 4000);
    }

    #[test]
    fn unknown_command_names_are_reported_at_the_command() {
        // The parser accepts any identifier; the evaluator reports an unknown
        // one. A block defined inside an open pattern is also rejected.
        let err = render(": sinex\n").unwrap_err();
        assert!(
            err.message.contains("unknown command 'sinex'"),
            "{}",
            err.message
        );
        let err = render(": sine\nfoo:\nosc\n").unwrap_err();
        assert!(err.message.contains("before a pattern"), "{}", err.message);
    }

    #[test]
    fn a_pre_bus_gain_envelope_extends_the_voice() {
        // One 0.5 s step (4000 samples); the 0.5 s release on the pre-bus gain
        // extends the voice to 1 s.
        let render = render_ok(
            "bpm=120 step=1b sr=8000\n~e: adsr attack=0s:lin decay=0s:lin sustain=1 release=0.5s:lin\nblk:\nosc wave=sine pitch=$pitch\ngain level=$amp*~e\n\n: blk pitch=C4 amp=0.5\n",
        );
        assert_eq!(render.samples.len(), 8000);
    }

    #[test]
    fn dsp_scalar_errors_are_eager() {
        // A scalar division by zero in a pre-bus DSP parameter fails at
        // compile time, even though the command is otherwise one silent step.
        let err = render("blk:\nosc\nfilter freq=1/0\n\n: blk\n").unwrap_err();
        assert!(err.message.contains("division by zero"), "{}", err.message);
        let err = render("blk:\nosc pw=1/&z\n\n&z: 0\n: blk\n").unwrap_err();
        assert!(err.message.contains("division by zero"), "{}", err.message);
    }

    #[test]
    fn block_braced_defaults_and_mono_stereo_downmix() {
        let source = "\
sr=8000 ch=2 bpm=120 step=0.25b
blk:
osc wave=${wave=saw} pitch=$pitch+${semi=0} detune=${detune=0}
filter type=${ftype=lp24} freq=${cutoff=1200} q=${q=1.2} drive=${drive=0.1}
gain level=$amp
bus unison=${unison=1} detune=${u.detune=0} spread=${u.spread=0} phase=${u.phase=0} transpose=${u.transpose=0} tail=${tail=0.1s}
pan pos=${pan=0}

&0: 047
: blk degree=&0 root=D4 amp=0.2 unison=3 u.detune=0.15 u.spread=0.9 u.phase=0.4 u.transpose=0.05 pan=-0.2
";
        let stereo = render(source).unwrap();
        assert_eq!(stereo.channels, 2);
        assert!(stereo
            .samples
            .iter()
            .all(|s| s.is_finite() && (-1.0..=1.0).contains(s)));
        assert!(stereo.samples.chunks(2).any(|f| f[0] != f[1]));

        let mono = render(&source.replace("ch=2", "ch=1")).unwrap();
        assert_eq!(mono.channels, 1);
        assert_eq!(mono.samples.len(), stereo.samples.len() / 2);
        for (m, s) in mono.samples.iter().zip(stereo.samples.chunks(2)) {
            assert!((m - 0.5 * (s[0] + s[1])).abs() < 1e-12);
        }
    }

    #[test]
    fn block_stack_routing_dual_osc_sub_and_ring_mod() {
        // Exercises `dup`, `swap`, `over`, `rot`, `mul`, `mix`, `add`, `sub`,
        // and `drop` in a dual-oscillator + sub + ring-modulation graph.
        let source = "\
sr=8000 ch=2 bpm=120 step=0.25b
~mod: env attack=4ms decay=80ms:exp
synth:
osc wave=saw pitch=$pitch+7 pw=0.5 sync=1 sync.pitch=$pitch
dup
dup
osc wave=pulse pitch=$pitch pw=0.5-~mod*0.25 detune=0.06 fm=~mod*0.5
swap
osc wave=pulse pitch=$pitch-12 pw=0.5 detune=0.04 fm=0
mix balance=0.35
over
over
mul
rot
swap
mix balance=0.25
mix balance=0.5
dup
dup
add
swap
sub
dup
drop
gain level=$amp
bus tail=0s

: synth pitch=D4 amp=0.2
";
        let out = render(source).unwrap();
        assert!(out
            .samples
            .iter()
            .all(|s| s.is_finite() && (-1.0..=1.0).contains(s)));
        assert!(out.samples.iter().any(|&s| s != 0.0));
    }

    #[test]
    fn block_osc_noise_sync_and_post_bus_fx_building_blocks() {
        // Exercises hard-synced noise, bp12/hp12 filters, distort (asym/hard),
        // crush, phaser, pingpong delay with fractional beat time and spread,
        // and LFO-modulated pan across concurrent commands and sequential patterns.
        let source = "\
sr=12000 ch=2 bpm=120 step=0.25b scale=minor root=D4
~p.env: env attack=2ms decay=60ms:exp
~pad.amp: adsr attack=20ms decay=40ms:exp sustain=0.6 release=40ms:exp
~pad.flt: adsr attack=10ms decay=50ms:exp sustain=0.3 release=30ms:exp
~sweep: lfo shape=sine period=2b sync=free
~vib: lfo shape=tri rate=5hz sync=key
~panlfo: lfo shape=sine period=1b sync=free

perc:
osc wave=tri pitch=$pitch+~p.env*7
osc wave=noise sync=1 sync.pitch=$pitch seed=47
mix balance=0.45
filter type=bp12 freq=1100+~p.env*1200 q=2 track=0.5
gain level=$amp*~p.env
bus tail=0.2s
distort type=asym drive=0.25 cutoff=3000 level=0.5
pan pos=~panlfo*0.8
delay type=pingpong time=3/8b spread=5ms feedback=0.25 tone=-0.2 mix=0.25

fx:
osc wave=noise seed=73
filter type=hp12 freq=1200+~sweep*400 q=1.5
gain level=$amp*~pad.amp
bus tail=0.2s
distort type=hard drive=0.2 cutoff=5000 level=0.4
crush rate=4000 bits=6 mix=0.5
phaser stages=4 depth=0.7 rate=0.6 feedback=0.35 mix=0.45
eq freq=900 gain=2 q=1 tone=0.15
chorus voices=2 delay=10ms depth=0.25 rate=0.4 feedback=0.1 level=0.25

&p: 0.42
: perc degree=&p amp=0.2
: fx degree=&p amp=0.15 cutoff=600+~pad.flt*800 transpose=~vib*0.15

: perc degree=&p amp=0.2
";
        let out = render(source).unwrap();
        assert_eq!(out.channels, 2);
        assert!(out
            .samples
            .iter()
            .all(|s| s.is_finite() && (-1.0..=1.0).contains(s)));
        assert!(out.samples.chunks(2).any(|f| f[0] != f[1]));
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
        let render =
            render_ok("bpm=120 step=1b sr=8\n&levels: z0\n: sine pitch=C4 amp=&levels/2\n");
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
            render_ok("bpm=120 step=1b sr=8\n&0: 0123\n: sine pitch=C4+&0 \\\n       amp=0.25\n");
        let plain = render_ok("bpm=120 step=1b sr=8\n&0: 0123\n: sine pitch=C4+&0 amp=0.25\n");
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
    fn non_modulatable_builtins_reject_signals() {
        // A signal reference is only meaningful for pitch, transpose, and amp;
        // using one on an unsupported parameter is a parse error.
        assert!(render(
            "bpm=120 step=1b sr=8\n~env: adsr attack=0s:lin decay=0s:lin sustain=1 release=0s:lin\n: sine step=~env\n"
        )
        .is_err());
        assert!(render(
            "bpm=120 step=1b sr=8\n~env: adsr attack=0s:lin decay=0s:lin sustain=1 release=0s:lin\n: sine dur=~env\n"
        )
        .is_err());
    }
    #[test]
    fn plan_example_groups_five_onsets_into_two_voices() {
        let render = render_ok(
            "bpm=120\nstep=0.25s\nsr=48000\nch=2\n\n&melody: 02468\n&stepsizes: 11111\n&ties: 01101\n\n: sine pitch=C4+&melody \\\n       step=$step*&stepsizes \\\n       dur=0.3s \\\n       tie=&ties \\\n       amp=0.4\n",
        );
        assert_eq!(render.sample_rate, 48000);
        assert_eq!(render.channels, 2);
        // Five 0.25 s steps = 1.25 s of logical time; the final note's 0.3 s
        // release extends the rendered buffer to 1.3 s. `ch=2` interleaves two
        // samples per frame: 1.3 s * 48000 * 2.
        assert_eq!(render.samples.len(), 124_800);
    }

    #[test]
    fn scalar_amp_without_an_envelope_stops_abruptly() {
        let render = render_ok("bpm=120 step=1b sr=8\n: sine pitch=C4 dur=0.25s amp=0.5\n");
        assert_eq!(render.samples.len(), 4);
        assert!(render.samples[2..].iter().all(|&s| s == 0.0));
    }

    #[test]
    fn step_dur_and_tie_sequences_set_the_note_count() {
        let by_step = render_ok("bpm=120 sr=8\n&s: 1111\n: sine step=&s*1b amp=0.5\n");
        assert_eq!(by_step.samples.len(), 16);
        let by_tie = render_ok("bpm=120 sr=8\n&t: 0000\n: sine step=1b tie=&t amp=0.5\n");
        assert_eq!(by_tie.samples.len(), 16);
        let by_dur = render_ok("bpm=120 sr=8\n&d: 1111\n: sine step=1b dur=1b*&d amp=0.5\n");
        assert_eq!(by_dur.samples.len(), 16);
    }

    #[test]
    fn later_untied_notes_resolve_slide_targets_directly() {
        let slid = render_ok(
            "bpm=120 step=1b sr=8\n~s: slide dur=0.25s:lin\n&0: 05\n: sine pitch=~s<C4+&0 amp=0.5\n",
        );
        let plain = render_ok("bpm=120 step=1b sr=8\n&0: 05\n: sine pitch=C4+&0 amp=0.5\n");
        assert_eq!(slid.samples, plain.samples);
    }

    #[test]
    fn tied_slide_targets_update_the_established_signal() {
        let render = render_ok(
            "bpm=120 step=1b sr=8\n~s: slide dur=0.25s:lin\n&t0: 0\n&t: 01\n: sine pitch=~s<C4+&t0 tie=&t amp=0.5\n",
        );
        assert_eq!(render.samples.len(), 8);
    }

    #[test]
    fn tied_scalar_controls_keep_phase_and_change_at_onsets() {
        let render = render_ok(
            "bpm=120 step=1b sr=8\n&0: 012\n&t: 011\n: sine pitch=C4+&0 tie=&t amp=0.5\n",
        );
        assert_eq!(render.samples.len(), 12);
        assert!(render.samples.iter().any(|&s| s != 0.0));
    }

    #[test]
    fn multiple_envelopes_are_supported_in_amp() {
        // Two envelopes can be combined; the voice lives to the longest release.
        let render = render_ok(
            "bpm=120 step=1b sr=8\n~e1: adsr attack=0s:lin decay=0s:lin sustain=1 release=0.2s:lin\n~e2: adsr attack=0s:lin decay=0s:lin sustain=1 release=0.5s:lin\n: sine pitch=C4 dur=0.25s amp=~e1*~e2\n",
        );
        // gate 0.25 s + max release 0.5 s = 0.75 s at 8 Hz = 6 samples.
        assert_eq!(render.samples.len(), 6);
    }

    #[test]
    fn slides_coerce_for_both_modulatable_parameters() {
        // Pitch and amp both accept a slide signal with type coercion.
        assert!(render(
            "bpm=120 step=1b sr=8\n~s: slide dur=0.25s:lin\n&0: 05\n&t: 01\n: sine pitch=~s<C4+&0 tie=&t amp=0.5\n"
        )
        .is_ok());
        assert!(render(
            "bpm=120 step=1b sr=8\n~s: slide dur=0.25s:lin\n&0: z0\n&t: 01\n: sine amp=~s>0.5 tie=&t\n"
        )
        .is_ok());
    }

    // --- Direct MIDI pitch and modulatable transpose ---

    #[test]
    fn explicit_pitch_is_direct_midi() {
        let named = render_ok("bpm=120 step=1b sr=8\n: sine pitch=C4 amp=0.5\n");
        let numeric = render_ok("bpm=120 step=1b sr=8\n: sine pitch=60 amp=0.5\n");
        assert_eq!(named.samples, numeric.samples);
        // `&0` is a base-36 MIDI value with no implicit A4 offset.
        let slot = render_ok("bpm=120 step=1b sr=8\n&0: 0\n: sine pitch=&0 amp=0.5\n");
        let zero = render_ok("bpm=120 step=1b sr=8\n: sine pitch=0 amp=0.5\n");
        assert_eq!(slot.samples, zero.samples);
    }

    #[test]
    fn omitted_pitch_defaults_to_a4() {
        let omitted = render_ok("bpm=120 step=1b sr=8\n: sine amp=0.5\n");
        let explicit = render_ok("bpm=120 step=1b sr=8\n: sine pitch=A4 amp=0.5\n");
        assert_eq!(omitted.samples, explicit.samples);
    }

    #[test]
    fn transpose_applies_to_degree_and_is_modulatable() {
        // Transposing a degree by 12 semitones equals raising the degree by one
        // octave (seven scale degrees in a major scale).
        let transposed =
            render_ok("bpm=120 step=1b sr=8\n&0: 0\n: sine degree=&0 transpose=12 amp=0.4\n");
        let raised = render_ok("bpm=120 step=1b sr=8\n&0: 0\n: sine degree=&0+7 amp=0.4\n");
        assert_eq!(transposed.samples, raised.samples);
        // An envelope may now drive transpose.
        assert!(render(
            "bpm=120 step=1b sr=8\n~env: adsr attack=0.1s:lin decay=0s:lin sustain=1 release=0.1s:lin\n&0: 0123\n: sine degree=&0 transpose=~env*12 amp=0.4\n"
        )
        .is_ok());
    }

    // --- Voice lifetime from amp envelopes ---

    #[test]
    fn voice_lifetime_is_gate_plus_max_release() {
        let sum = render_ok(
            "bpm=120 step=1b sr=8\n~e1: adsr attack=0s:lin decay=0s:lin sustain=1 release=0.2s:lin\n~e2: adsr attack=0s:lin decay=0s:lin sustain=1 release=0.5s:lin\n: sine pitch=C4 dur=0.25s amp=(~e1+~e2)*0.4\n",
        );
        assert_eq!(sum.samples.len(), 6);
        // gate 0.25 s + release 0.4 s = 0.65 s, which rounds to 5 samples.
        let scaled = render_ok(
            "bpm=120 step=1b sr=8\n~e1: adsr attack=0s:lin decay=0s:lin sustain=1 release=0.4s:lin\n: sine pitch=C4 dur=0.25s amp=0.1+~e1*0.4\n",
        );
        assert_eq!(scaled.samples.len(), 5);
    }

    #[test]
    fn pitch_envelopes_do_not_extend_the_voice_by_themselves() {
        let plain = render_ok(
            "bpm=120 step=1b sr=8\n~env: adsr attack=0.1s:lin decay=0s:lin sustain=1 release=0.5s:lin\n: sine pitch=C4+~env*12 amp=0.5\n",
        );
        // Logical end 0.5 s (4 samples); the pitch envelope must not extend it.
        assert_eq!(plain.samples.len(), 4);
        // With an amp envelope, the pitch envelope keeps evaluating through the
        // release tail.
        let extended = render_ok(
            "bpm=120 step=1b sr=8\n~env: adsr attack=0.1s:lin decay=0s:lin sustain=1 release=0.5s:lin\n~amp: adsr attack=0s:lin decay=0s:lin sustain=1 release=0.5s:lin\n: sine pitch=C4+~env*12 amp=~amp\n",
        );
        assert_eq!(extended.samples.len(), 8);
    }

    #[test]
    fn one_shot_envelope_longer_than_gate_extends_the_buffer() {
        // Logical step 0.1 s; a one-shot decay of 0.5 s rings the voice out to
        // 0.5 s (4 samples), past the logical end.
        let render = render_ok(
            "bpm=120 step=0.1s sr=8\n~pluck: env decay=0.5s\n: sine pitch=C4 amp=~pluck\n",
        );
        assert_eq!(render.samples.len(), 4);
        assert!(render.samples.iter().any(|&s| s != 0.0));

        // A tiny positive `dur` rounds the gate to zero samples but still rings
        // out to the one-shot duration.
        let tiny = render_ok(
            "bpm=120 step=0.1s sr=8\n~pluck: env decay=0.5s\n: sine pitch=C4 dur=0.01s amp=~pluck\n",
        );
        assert_eq!(tiny.samples.len(), 4);
    }

    #[test]
    fn one_shot_envelope_shorter_than_gate_keeps_the_voice_alive() {
        // A 0.2 s one-shot inside a 1 s gate stays until the gate, silent
        // after the one-shot finishes.
        let render = render_ok(
            "bpm=120 step=0.1s sr=8\n~pluck: env decay=0.2s\n: sine pitch=C4 dur=1s amp=~pluck\n",
        );
        assert_eq!(render.samples.len(), 8);
        assert!(
            render.samples[2..].iter().all(|&s| s == 0.0),
            "{:?}",
            render.samples
        );
    }

    #[test]
    fn mixed_one_shot_and_gated_envelopes_extend_to_the_maximum() {
        // Gate 0.1 s; one-shot 0.5 s; gated 0.1 + 0.25 s. The voice lives until
        // the maximum, 0.5 s (4 samples).
        let render = render_ok(
            "bpm=120 step=0.1s sr=8\n~pluck: env decay=0.5s\n~pad: env decay=0.1s sustain=0.5 release=0.25s\n: sine pitch=C4 amp=(~pluck+~pad)*0.4\n",
        );
        assert_eq!(render.samples.len(), 4);
    }

    #[test]
    fn one_shot_amp_in_a_block_gain_extends_the_voice() {
        // Forwarding a one-shot envelope via `$amp` into `gain level` extends
        // the voice to 0.5 s (4 samples).
        let via_amp = render_ok(
            "bpm=120 step=0.1s sr=8\n~pluck: env decay=0.5s\nblk:\nosc wave=sine pitch=$pitch\ngain level=$amp*0.5\n\n: blk pitch=C4 amp=~pluck\n",
        );
        assert_eq!(via_amp.samples.len(), 4);
        assert!(via_amp.samples.iter().any(|&s| s != 0.0));

        // The block's `gain level` may also reference the envelope directly.
        let direct = render_ok(
            "bpm=120 step=0.1s sr=8\n~pluck: env decay=0.5s\nblk:\nosc wave=sine pitch=$pitch\ngain level=~pluck*0.5\n\n: blk pitch=C4 amp=1\n",
        );
        assert_eq!(direct.samples.len(), 4);
        assert_eq!(direct.samples, via_amp.samples);

        // A block that ignores the one-shot amp stays at the gate (one sample).
        let unused = render_ok(
            "bpm=120 step=0.1s sr=8\n~pluck: env decay=0.5s\nfixed:\nosc wave=sine pitch=$pitch\ngain level=0.2\n\n: fixed pitch=C4 amp=~pluck\n",
        );
        assert_eq!(unused.samples.len(), 1);
    }

    #[test]
    fn one_shot_envelope_outside_amp_does_not_extend_the_voice() {
        for param in ["pitch=C4+~pluck*12", "transpose=~pluck*12"] {
            let render = render_ok(&format!(
                "bpm=120 step=0.1s sr=8\n~pluck: env decay=0.5s\n: sine {param} amp=0.5\n"
            ));
            assert_eq!(render.samples.len(), 1, "{param}");
        }
    }

    #[test]
    fn tied_notes_do_not_retrigger_a_one_shot_envelope() {
        // Two tied notes over 1 s; the one-shot triggers once at the first
        // onset and matches a single 1 s note sample-for-sample.
        let tied = render_ok(
            "bpm=120 step=0.5s sr=8\n~pluck: env decay=1s\n&t: 01\n: sine pitch=C4 tie=&t amp=~pluck\n",
        );
        let single = render_ok(
            "bpm=120 step=0.5s sr=8\n~pluck: env decay=1s\n: sine pitch=C4 dur=1s amp=~pluck\n",
        );
        assert_eq!(tied.samples.len(), 8);
        assert_eq!(tied.samples, single.samples);

        // A shorter 0.5 s one-shot finishes before the tied onset and stays
        // silent across the second note rather than retriggering.
        let short = render_ok(
            "bpm=120 step=0.5s sr=8\n~pluck: env decay=0.5s\n&t: 01\n: sine pitch=C4 tie=&t amp=~pluck\n",
        );
        assert_eq!(short.samples.len(), 8);
        assert!(short.samples[..4].iter().any(|&s| s != 0.0));
        assert!(short.samples[4..].iter().all(|&s| s == 0.0));
    }

    // --- Division by zero and non-finite results ---

    #[test]
    fn pure_scalar_division_by_zero_fails_eagerly() {
        assert!(render("bpm=120 step=1b sr=8\n: sine pitch=. amp=1/0\n").is_err());
        assert!(
            render("bpm=120 step=1b sr=8\n&rest: .\n: sine pitch=&rest+1/0 amp=0.5\n").is_err()
        );
        assert!(
            render("bpm=120 step=1b sr=8\n&zero: 0\n: sine pitch=. amp=&zero/&zero\n").is_err()
        );
    }

    #[test]
    fn mixed_division_by_a_pure_zero_fails_eagerly() {
        let env = "~env: adsr attack=0s:lin decay=0s:lin sustain=1 release=0s:lin";
        assert!(render(&format!(
            "bpm=120 step=1b sr=8\n{env}\n: sine pitch=C4 amp=~env/0\n"
        ))
        .is_err());
        assert!(render(&format!(
            "bpm=120 step=1b sr=8\n{env}\n&zero: 0\n: sine pitch=C4 amp=~env/&zero\n"
        ))
        .is_err());
    }

    #[test]
    fn per_sample_division_by_zero_is_reported() {
        // The envelope starts at 0, so the division fails at sample 0.
        let err = render(
            "bpm=120 step=1b sr=8\n~env: adsr attack=1s:lin decay=0s:lin sustain=1 release=0s:lin\n: sine pitch=C4 amp=0.5/~env\n",
        )
        .unwrap_err();
        assert!(err.message.contains("division by zero"), "{}", err.message);
        // Keeping the denominator positive succeeds.
        assert!(render(
            "bpm=120 step=1b sr=8\n~env: adsr attack=1s:lin decay=0s:lin sustain=1 release=0s:lin\n: sine pitch=C4 amp=0.5/(1+~env)\n"
        )
        .is_ok());
    }

    // --- Independent tied rests ---

    #[test]
    fn tied_rests_hold_each_parameter_independently() {
        // `&t` is a rest on the tied step, so transpose holds while pitch moves.
        assert!(render(
            "bpm=120 step=1b sr=8\n&p: 05\n&t: 5.\n&ties: 01\n: sine pitch=C4+&p transpose=&t tie=&ties amp=0.4\n"
        )
        .is_ok());
        // `&p` is a rest on the tied step, so pitch holds while transpose moves.
        assert!(render(
            "bpm=120 step=1b sr=8\n&p: 0.\n&t: 05\n&ties: 01\n: sine pitch=C4+&p transpose=&t tie=&ties amp=0.4\n"
        )
        .is_ok());
    }

    #[test]
    fn untied_transpose_or_pitch_rest_starts_no_voice() {
        // Both untied steps are rests, so the whole command is silent.
        let render = render_ok(
            "bpm=120 step=1b sr=8\n&p: 7.\n&t: .5\n: sine pitch=C4+&p transpose=&t amp=0.4\n",
        );
        assert!(render.samples.iter().all(|&sample| sample == 0.0));
    }

    #[test]
    fn tied_rest_holds_slot_while_envelope_advances() {
        assert!(render(
            "bpm=120 step=1b sr=8\n~env: adsr attack=0.1s:lin decay=0s:lin sustain=1 release=0.1s:lin\n&p: 0.\n&ties: 01\n: sine pitch=C4+&p+~env*12 tie=&ties dur=0.5s amp=0.4\n"
        )
        .is_ok());
    }

    // --- Slides inside expressions ---

    #[test]
    fn multiple_slides_in_one_expression_are_independent() {
        assert!(render(
            "bpm=120 step=1b sr=8\n~s1: slide dur=0.25s:lin\n~s2: slide dur=0.25s:lin\n&a: 05\n&b: 70\n&t: 01\n: sine pitch=~s1<&a+~s2<&b tie=&t amp=0.4\n"
        )
        .is_ok());
    }

    #[test]
    fn zero_gate_slide_holds_its_target_through_the_release_tail() {
        let prefix = "bpm=120 sr=8\n~amp: adsr attack=0s:lin decay=0s:lin sustain=1 release=0.5s:lin\n~s: slide dur=0.1s:lin\n";
        let slid = render_ok(&format!("{prefix}: sine step=0.01s pitch=~s<C4 amp=~amp\n"));
        let scalar = render_ok(&format!("{prefix}: sine step=0.01s pitch=C4 amp=~amp\n"));
        assert_eq!(slid.samples, scalar.samples);
        assert!(slid.samples.iter().any(|&sample| sample != 0.0));
    }

    // --- Note literals, signals, and variables in signal expressions ---

    #[test]
    fn note_literals_are_only_allowed_in_pitch() {
        assert!(render("bpm=120 step=1b sr=8\n: sine amp=C4\n").is_err());
        assert!(render("bpm=120 step=1b sr=8\n: sine transpose=C4\n").is_err());
        let env = "~env: adsr attack=0s:lin decay=0s:lin sustain=1 release=0s:lin";
        for pitch in ["C4", "~env*12+C4", "C4-1", "C-4", "db3+~env*2"] {
            assert!(
                render(&format!(
                    "bpm=120 step=1b sr=8\n{env}\n: sine pitch={pitch} amp=0.2\n"
                ))
                .is_ok(),
                "pitch={pitch}"
            );
        }
    }

    #[test]
    fn signal_kinds_are_validated() {
        // An envelope cannot take a slide operator, and a slide needs one.
        assert!(render(
            "bpm=120 step=1b sr=8\n~env: adsr attack=0s:lin decay=0s:lin sustain=1 release=0s:lin\n: sine pitch=~env<C4 amp=0.5\n"
        )
        .is_err());
        assert!(
            render("bpm=120 step=1b sr=8\n~s: slide dur=0.1s:lin\n: sine pitch=~s amp=0.5\n")
                .is_err()
        );
    }

    #[test]
    fn variables_expand_into_signal_expressions() {
        assert!(render(
            "bpm=120 step=1b sr=8\n~env: adsr attack=0.1s:lin decay=0s:lin sustain=1 release=0.1s:lin\nmod=~env*12\n: sine pitch=C4+$mod amp=~env\n"
        )
        .is_ok());
    }

    #[test]
    fn signal_slots_participate_in_pattern_fill() {
        // `&vel` appears only inside `~env*&vel`, but still sets the note count.
        let render = render_ok(
            "bpm=120 sr=8\n&vel: 0z\n~env: adsr attack=0s:lin decay=0s:lin sustain=1 release=0s:lin\n: sine pitch=C4 amp=~env*&vel\n",
        );
        assert_eq!(render.samples.len(), 8);
    }

    // --- Review regression tests ---

    #[test]
    fn crush_bits_works_inside_block() {
        let r = render_ok(
            "sr=8000 bpm=120 step=0.1s\ncr:\nosc wave=saw\ncrush rate=2000 bits=4 mix=1\ngain level=0.3\n\n: cr pitch=C4\n",
        );
        assert!(r.samples.iter().any(|&s| s != 0.0));
    }

    #[test]
    fn filter_works_post_bus_and_tracks_transpose() {
        // Post-bus filter without `track=` must succeed.
        let post = render_ok(
            "sr=8000 bpm=120 step=0.1s\npf:\nosc wave=saw\ngain level=0.2\nbus tail=0s\nfilter type=lp12 freq=800\n\n: pf pitch=C4\n",
        );
        assert!(post.samples.iter().any(|&s| s != 0.0));

        // Pre-bus `filter track=1` must track `transpose` as well as `pitch`.
        let low = render_ok(
            "sr=8000 bpm=120 step=0.1s\ntf:\nosc wave=saw pitch=C3\nfilter type=lp12 freq=300 track=1\ngain level=0.3\n\n: tf pitch=C4 transpose=0\n",
        );
        let high = render_ok(
            "sr=8000 bpm=120 step=0.1s\ntf:\nosc wave=saw pitch=C3\nfilter type=lp12 freq=300 track=1\ngain level=0.3\n\n: tf pitch=C4 transpose=24\n",
        );
        let rms = |s: &[f64]| (s.iter().map(|v| v * v).sum::<f64>() / s.len() as f64).sqrt();
        assert!(
            rms(&high.samples) > rms(&low.samples) * 1.1,
            "transposed key tracking had no effect: {} vs {}",
            rms(&high.samples),
            rms(&low.samples)
        );
    }

    #[test]
    fn bus_tail_uses_command_sample_rate() {
        // At sr=1000, a 0.1s note with a 0.2s tail ceiling must cap at ~300
        // samples, never inflating to 48000-Hz sample counts (~9600 samples).
        let r = render_ok(
            "sr=1000 ch=1 bpm=120 step=0.1s\ndel:\nosc wave=sine\ngain level=0.2\nbus tail=0.2s\ndelay type=stereo time=50ms feedback=0.95 mix=0.5\n\n: del pitch=A4\n",
        );
        assert!(
            r.samples.len() <= 300,
            "tail cap used stale sample rate: {} samples",
            r.samples.len()
        );
        assert!(r.samples.len() > 150, "tail was unexpectedly short");
    }

    #[test]
    fn osc_phase_expands_free_from_default_or_variable() {
        let r = render_ok(
            "sr=8000 bpm=120 step=0.05s\np:\nosc wave=sine phase=${ph=free}\ngain level=0.2\n\n: p pitch=A4\n",
        );
        assert!(r.samples.iter().any(|&s| s != 0.0));
        // Deterministic `phase=free` starts at a nonzero phase on voice 0.
        assert!(r.samples[0].abs() > 1e-6);
    }

    #[test]
    fn unused_command_amp_envelope_does_not_extend_block_voice() {
        // Block ignores `$amp`; command `amp=~env` must not extend voice end.
        let unused = render_ok(
            "sr=100 bpm=120 step=0.1s\n~env: adsr attack=0s:lin decay=0s:lin sustain=1 release=0.5s:lin\nfixed:\nosc wave=sine\ngain level=0.2\n\n: fixed pitch=A4 amp=~env\n",
        );
        assert_eq!(unused.samples.len(), 10);

        // Block references `$amp` in `gain level=$amp`; voice extends by 0.5s.
        let used = render_ok(
            "sr=100 bpm=120 step=0.1s\n~env: adsr attack=0s:lin decay=0s:lin sustain=1 release=0.5s:lin\nuses_amp:\nosc wave=sine\ngain level=$amp*0.2\n\n: uses_amp pitch=A4 amp=~env\n",
        );
        assert_eq!(used.samples.len(), 60);
    }

    #[test]
    fn runtime_non_finite_mod_fails() {
        let big = format!("1{}", "0".repeat(100));
        let score = format!(
            "sr=100 ch=1 bpm=120 step=0.1s\nbig={big}\n~env: adsr attack=0s:lin decay=0s:lin sustain=1 release=0s:lin\nboom:\nosc wave=pulse pw=(~env*$big)*(~env*$big)*(~env*$big)*(~env*$big)\ngain level=0.2\n\n: boom pitch=A4\n"
        );
        let err = render(&score).unwrap_err();
        assert!(err.message.contains("non-finite"), "{}", err.message);
    }

    #[test]
    fn block_local_assignment_error_reports_assignment_line() {
        let err = render(
            "sr=100 ch=1 bpm=120 step=0.1s\nb:\nosc wave=sine\nbad=$missing\ngain level=$bad\n\n: b pitch=A4\n",
        )
        .unwrap_err();
        assert_eq!(
            err.line,
            Some(4),
            "got line {:?}: {}",
            err.line,
            err.message
        );
    }

    // --- Modular routing: taps, feedback, CV, buses, sidechaining ---

    /// Compare two renders over their common prefix.
    fn assert_prefix_eq(a: &Render, b: &Render, tolerance: f64) {
        assert_eq!(a.sample_rate, b.sample_rate);
        assert_eq!(a.channels, b.channels);
        let n = a.samples.len().min(b.samples.len());
        assert!(n > 0, "empty render");
        for index in 0..n {
            assert!(
                (a.samples[index] - b.samples[index]).abs() <= tolerance,
                "sample {}: {} vs {}",
                index,
                a.samples[index],
                b.samples[index]
            );
        }
    }

    #[test]
    fn taps_bind_and_modulate_at_audio_rate() {
        // `>x` peeks, leaving the oscillator on the stack for the filter; the
        // tap drives the cutoff.
        let out = render(
            "sr=8000 ch=1 bpm=120 step=1b\nblk:\nosc pitch=$pitch >x\ngain level=$amp\nfilter freq=800+$x*400\n\n: blk pitch=C4 amp=0.3\n",
        )
        .unwrap();
        assert!(out.samples.iter().all(|s| s.is_finite() && s.abs() <= 1.0));
    }

    #[test]
    fn tap_pop_consumes_and_re_tapping_shadows() {
        // The second `>p` binds `$p` to the second oscillator for later lines,
        // while the second oscillator's own pitch reads the first tap.
        let out = render(
            "sr=8000 ch=1 bpm=120 step=1b\nblk:\nosc pitch=$pitch >p\nosc pitch=$p+12 >p\nadd\ngain level=$amp*0.2\n\n: blk pitch=C4 amp=0.3\n",
        )
        .unwrap();
        assert!(!out.samples.is_empty());
        // A `>>` tap removes its value, so the block still leaves one signal.
        assert!(render(
            "sr=8000 ch=1 bpm=120 step=1b\nblk:\nosc pitch=$pitch >>p\n$p\ngain level=$amp*0.2\n\n: blk pitch=C4 amp=0.3\n",
        )
        .is_ok());
    }

    #[test]
    fn signal_push_preserves_stereo_and_downsamples_in_scalars() {
        // A bare `$tap` push keeps the full stereo frame; in a scalar signal
        // expression the tap is the mono downmix.
        let stereo = render(
            "sr=8000 ch=2 bpm=120 step=1b\nblk:\nosc pitch=$pitch >x\npan pos=1\n$x\nadd\ngain level=$amp*0.2\n\n: blk pitch=C4 amp=0.3\n",
        )
        .unwrap();
        assert!(stereo.samples.iter().all(|s| s.is_finite()));
        // The pushed tap preserves both channels of the pre-pan oscillator.
        assert!(stereo.samples.iter().any(|s| *s != 0.0));
    }

    #[test]
    fn taps_reject_scalar_and_post_bus_use() {
        let err = render("blk:\nosc >x\ndelay time=$x\n\n: blk\n").unwrap_err();
        assert!(
            err.message.contains("scalar value is required"),
            "{}",
            err.message
        );
        let err = render("blk:\nosc >x\nbus\ngain level=$x\n\n: blk\n").unwrap_err();
        assert!(
            err.message.contains("pre-bus signal taps"),
            "{}",
            err.message
        );
        let err = render("blk:\nosc >x\nbus\n$x\ngain level=1\n\n: blk\n").unwrap_err();
        assert!(
            err.message.contains("pre-bus signal taps"),
            "{}",
            err.message
        );
    }

    #[test]
    fn feedback_reads_the_previous_sample() {
        // A square LFO at rate 0 is a constant +1; `<x` reads the previous
        // sample, so sample 0 is silence and every later sample is 0.5.
        let out = render(
            "sr=8000 ch=1 bpm=120 step=1b\nblk:\nlfo shape=square rate=0 >>x\n<x\ngain level=0.5\n\n: blk pitch=C4 amp=1\n",
        )
        .unwrap();
        assert_eq!(out.samples[0], 0.0);
        assert!((out.samples[1] - 0.5).abs() < 1e-12);
        assert!((out.samples[100] - 0.5).abs() < 1e-12);
    }

    #[test]
    fn env_through_a_tap_preserves_voice_lifetime() {
        // `~e` flows through `slew` into a tap, and `gain level=$e` must still
        // observe the envelope's release so the voice rings for 1.0 s.
        let out = render(
            "sr=8000 ch=1 bpm=120 step=1b\n~e: env decay=0.05s sustain=0 release=0.5s:lin\n\nblk:\nosc pitch=$pitch\n~e\nslew rise=0s fall=0s >>e\ngain level=$e\n\n: blk pitch=C4 amp=1\n",
        )
        .unwrap();
        // gate (0.5 s) + release (0.5 s) = 8000 samples.
        assert!(
            (7900..=8100).contains(&out.samples.len()),
            "len {}",
            out.samples.len()
        );
    }

    #[test]
    fn tap_suffix_parse_and_compile_errors() {
        // At most one suffix, no standalone suffix, and no timing builtins.
        assert!(render("blk:\nosc >a >b\n\n: blk\n").is_err());
        assert!(render("blk:\n>a\n\n: blk\n").is_err());
        assert!(render("blk:\nosc >bpm\n\n: blk\n").is_err());
        let err = render("blk:\nosc\nbus >a\n\n: blk\n").unwrap_err();
        assert!(err.message.contains("tap suffix"), "{}", err.message);
    }

    #[test]
    fn routing_parse_and_compile_errors() {
        assert!(render("sr=8000 ch=2\n: sine >>@a >>@b\n").is_err());
        assert!(render("sr=8000 ch=2\n: sine >>@a*0.5\n").is_err());
        let err = render("sr=8000 ch=2\n: sine >@a >@a\n").unwrap_err();
        assert!(err.message.contains("duplicate send"), "{}", err.message);
        let err = render("blk:\n@master\ngain level=1\n\n: blk\n").unwrap_err();
        assert!(err.message.contains("@master"), "{}", err.message);
    }

    #[test]
    fn buses_can_be_read_in_a_post_bus_section() {
        let out = render(
            "sr=8000 ch=2 bpm=120 step=1b\n: sine pitch=C2 amp=0.5 >>@kick\n\nblk:\nosc pitch=$pitch\nbus\n@kick >>k\ngain level=0.2\n\n: blk pitch=C4 amp=1\n",
        );
        assert!(out.is_ok(), "{:?}", out.err());
    }

    #[test]
    fn lfo_signal_can_be_processed_and_tapped() {
        let out = render(
            "sr=8000 ch=1 bpm=120 step=1b\n~v: lfo shape=sine rate=2\n\nblk:\n~v\nslew rise=0s fall=0s >>t\nosc pitch=$pitch+$t*2\ngain level=$amp*0.2\n\n: blk pitch=C4 amp=1\n",
        );
        assert!(out.is_ok(), "{:?}", out.err());
        assert!(out
            .unwrap()
            .samples
            .iter()
            .all(|s| s.is_finite() && s.abs() <= 0.2001));
    }

    #[test]
    fn feedback_differentiator_uses_the_write_before_it() {
        // `>x` before `<x` reads the previous oscillator sample even though the
        // write happens first.
        let out = render(
            "sr=8000 ch=1 bpm=120 step=1b\nblk:\nosc pitch=$pitch >x\n<x\nsub\ngain level=$amp*0.1\n\n: blk pitch=C4 amp=1\n",
        )
        .unwrap();
        assert!(out.samples.iter().all(|s| s.is_finite()));
        assert!(out.samples.iter().any(|s| *s != 0.0));
    }

    #[test]
    fn taps_flow_into_sub_blocks_via_expansion() {
        let out = render(
            "sr=8000 ch=1 bpm=120 step=1b\nhelper:\ngain level=$g\n\nblk:\nosc pitch=$pitch >o\nhelper g=$o\ngain level=$amp*0.1\n\n: blk pitch=C4 amp=1\n",
        );
        assert!(out.is_ok(), "{:?}", out.err());
        // A tap created inside a sub-block does not leak to the caller.
        let err = render(
            "sr=8000 ch=1 bpm=120 step=1b\nhelper:\ngain level=0.5 >inner\n\nblk:\nosc pitch=$pitch\nhelper\ngain level=$inner\n\n: blk pitch=C4 amp=1\n",
        )
        .unwrap_err();
        assert!(
            err.message.contains("undefined variable"),
            "{}",
            err.message
        );
    }

    #[test]
    fn unmatched_feedback_is_rejected() {
        let err = render("blk:\nosc\n<x\n\n: blk\n").unwrap_err();
        assert!(err.message.contains("feedback"), "{}", err.message);
        assert_eq!(err.line, Some(3));
    }

    #[test]
    fn block_lfo_word_renders_all_shapes() {
        for shape in ["sine", "tri", "saw", "square", "rand.step", "rand.smooth"] {
            let source = format!(
                "sr=8000 ch=1 bpm=120 step=1b\nblk:\nlfo shape={shape} rate=4 phase=free seed=3\ngain level=$amp*0.3\n\n: blk pitch=C4 amp=1\n"
            );
            let out = render(&source).unwrap();
            assert!(!out.samples.is_empty(), "{shape}");
            assert!(
                out.samples
                    .iter()
                    .all(|s| s.is_finite() && s.abs() <= 0.3001),
                "{shape}"
            );
        }
    }

    #[test]
    fn block_lfo_rate_is_modulated() {
        let constant = render(
            "sr=8000 ch=1 bpm=120 step=1b\nblk:\nlfo shape=saw rate=2\ngain level=$amp\n\n: blk pitch=C4 amp=0.3\n",
        )
        .unwrap();
        let modulated = render(
            "sr=8000 ch=1 bpm=120 step=1b\n~e: adsr attack=0.05s decay=0.05s sustain=0.5 release=0.05s\n\nblk:\nlfo shape=saw rate=2+~e*8\ngain level=$amp\n\n: blk pitch=C4 amp=0.3\n",
        )
        .unwrap();
        assert_ne!(constant.samples, modulated.samples);
        assert!(modulated.samples.iter().all(|s| s.is_finite()));
    }

    #[test]
    fn slew_bypasses_at_zero_and_follow_stays_bounded() {
        let bypass = render(
            "sr=8000 ch=1 bpm=120 step=1b\nblk:\nosc pitch=$pitch\nslew rise=0s fall=0s\ngain level=$amp*0.3\n\n: blk pitch=C4 amp=1\n",
        )
        .unwrap();
        let plain = render(
            "sr=8000 ch=1 bpm=120 step=1b\nblk:\nosc pitch=$pitch\ngain level=$amp*0.3\n\n: blk pitch=C4 amp=1\n",
        )
        .unwrap();
        assert_prefix_eq(&bypass, &plain, 1e-12);

        let followed = render(
            "sr=8000 ch=1 bpm=120 step=1b\nblk:\nosc pitch=$pitch\nfollow attack=1ms release=20ms\ngain level=$amp*0.3\n\n: blk pitch=C4 amp=1\n",
        )
        .unwrap();
        assert!(followed
            .samples
            .iter()
            .all(|s| s.is_finite() && *s >= -1e-9 && s.abs() <= 0.3001));
    }

    #[test]
    fn sh_latches_a_sampled_value() {
        // `sh` holds the input, so with a constant input it stays constant.
        let out = render(
            "sr=8000 ch=1 bpm=120 step=1b\nblk:\nosc pitch=$pitch\nlfo shape=square rate=4\nsh threshold=0\ngain level=$amp*0.3\n\n: blk pitch=C4 amp=1\n",
        )
        .unwrap();
        assert!(out
            .samples
            .iter()
            .all(|s| s.is_finite() && s.abs() <= 0.3001));
    }

    #[test]
    fn exclusive_route_replaces_master() {
        let routed = render(
            "sr=8000 ch=2 bpm=120 step=1b\n@drums:\ngain level=0.5\n\n: sine pitch=C4 amp=0.4 >>@drums\n",
        )
        .unwrap();
        let reference = render("sr=8000 ch=2 bpm=120 step=1b\n: sine pitch=C4 amp=0.2\n").unwrap();
        assert_prefix_eq(&routed, &reference, 1e-9);
    }

    #[test]
    fn parallel_send_scales_a_copy() {
        let sent = render(
            "sr=8000 ch=2 bpm=120 step=1b\n@dub:\ngain level=1\n\n: sine pitch=C4 amp=0.2 >@dub*0.5\n",
        )
        .unwrap();
        let reference = render("sr=8000 ch=2 bpm=120 step=1b\n: sine pitch=C4 amp=0.3\n").unwrap();
        assert_prefix_eq(&sent, &reference, 1e-9);
    }

    #[test]
    fn master_processing_attenuates_the_mix() {
        let processed = render(
            "sr=8000 ch=2 bpm=120 step=1b\n@master:\ngain level=0.5\n\n: sine pitch=C4 amp=0.8\n",
        )
        .unwrap();
        let reference = render("sr=8000 ch=2 bpm=120 step=1b\n: sine pitch=C4 amp=0.4\n").unwrap();
        assert_prefix_eq(&processed, &reference, 1e-9);
    }

    #[test]
    fn send_word_sends_a_modulated_copy() {
        let sent = render(
            "sr=8000 ch=2 bpm=120 step=1b\n@dub:\ngain level=1\n\nblk:\nosc pitch=$pitch\ngain level=$amp\nbus\nsend to=@dub level=0.5\ngain level=1\n\n: blk pitch=C4 amp=0.2\n",
        )
        .unwrap();
        let reference = render("sr=8000 ch=2 bpm=120 step=1b\n: sine pitch=C4 amp=0.3\n").unwrap();
        assert_prefix_eq(&sent, &reference, 1e-9);
    }

    #[test]
    fn bus_blocks_chain() {
        let chained = render(
            "sr=8000 ch=2 bpm=120 step=1b\n@drums: >>@sub\ngain level=0.5\n\n@sub:\ngain level=0.5\n\n: sine pitch=C4 amp=0.8 >>@drums\n",
        )
        .unwrap();
        let reference = render("sr=8000 ch=2 bpm=120 step=1b\n: sine pitch=C4 amp=0.2\n").unwrap();
        assert_prefix_eq(&chained, &reference, 1e-9);
    }

    #[test]
    fn bus_tail_persists_across_patterns() {
        let out = render(
            "sr=8000 ch=2 bpm=240 step=0.125s\n@echo: tail=1s\ndelay time=0.125s feedback=0.4 mix=0.5\n\n: sine pitch=C4 amp=0.2 dur=0.02s >>@echo\n\n: sine pitch=C4 amp=0.2 dur=0.02s\n",
        )
        .unwrap();
        // The delayed echo keeps ringing after the second pattern ends.
        assert!(out.samples.iter().any(|s| s.abs() > 1e-4));
    }

    #[test]
    fn undefined_and_cyclic_buses_are_rejected() {
        let err = render("sr=8000 ch=2\n: sine >>@typo\n").unwrap_err();
        assert!(err.message.contains("undefined bus"), "{}", err.message);

        let err = render(
            "sr=8000 ch=2\n@a: >>@b\ngain level=1\n\n@b: >>@a\ngain level=1\n\n: sine >>@a\n",
        )
        .unwrap_err();
        assert!(err.message.contains("cyclic"), "{}", err.message);
    }

    #[test]
    fn sidechain_compression_ducks_the_bass() {
        let plain = render(
            "sr=8000 ch=2 bpm=120 step=1b\n@bass:\ngain level=0.5\n\n: sine pitch=C3 amp=0.4 >>@bass\n",
        )
        .unwrap();
        let ducked = render(
            "sr=8000 ch=2 bpm=120 step=1b\n: sine pitch=C2 amp=0.5 >>@kick\n\n@bass:\n@kick >>sc\ncompress threshold=-30 ratio=8 attack=1ms release=50ms sidechain=$sc\ngain level=0.5\n\n: sine pitch=C3 amp=0.4 >>@bass\n",
        )
        .unwrap();
        let rms = |samples: &[f64]| {
            let sum: f64 = samples.iter().map(|s| s * s).sum();
            (sum / samples.len() as f64).sqrt()
        };
        assert!(rms(&ducked.samples) < rms(&plain.samples));
    }

    #[test]
    fn follow_and_gain_duck_the_bass() {
        let plain = render(
            "sr=8000 ch=2 bpm=120 step=1b\n@bass:\ngain level=0.5\n\n: sine pitch=C3 amp=0.4 >>@bass\n",
        )
        .unwrap();
        let ducked = render(
            "sr=8000 ch=2 bpm=120 step=1b\n@bass:\n@kick\nfollow attack=1ms release=80ms >>e\ngain level=0.5-$e*0.4\n\n: sine pitch=C2 amp=0.5 >>@kick\n: sine pitch=C3 amp=0.4 >>@bass\n",
        )
        .unwrap();
        let rms = |samples: &[f64]| {
            let sum: f64 = samples.iter().map(|s| s * s).sum();
            (sum / samples.len() as f64).sqrt()
        };
        assert!(rms(&ducked.samples) < rms(&plain.samples));
    }

    #[test]
    fn selection_keeps_deselected_feeders_for_validation() {
        // The feeder before `/` is deselected, but `@sc` is still considered
        // sent to, so the selected reader compiles.
        let out = render(
            "sr=8000 ch=2 bpm=120 step=1b\n: sine pitch=C2 amp=0.5 >>@sc\n\n/\n\n@bass:\n@sc >>s\ncompress threshold=-20 ratio=6 attack=1ms release=50ms sidechain=$s\ngain level=0.5\n\n: sine pitch=C3 amp=0.4 >>@bass\n",
        );
        assert!(out.is_ok(), "{:?}", out.err());
        // Without any feeder the read is an undefined bus.
        let err = render(
            "sr=8000 ch=2 bpm=120 step=1b\n@bass:\n@sc >>s\ncompress threshold=-20 ratio=6 attack=1ms release=50ms sidechain=$s\ngain level=0.5\n\n: sine pitch=C3 amp=0.4 >>@bass\n",
        )
        .unwrap_err();
        assert!(err.message.contains("undefined bus"), "{}", err.message);
    }

    #[test]
    fn defined_bus_readers_see_post_processed_output() {
        // `@b` has no direct feeder and reads `@a`'s processed output; both
        // buses route to master, so the mix is 0.5*sine + 0.5*sine.
        let out = render(
            "sr=8000 ch=2 bpm=120 step=1b\n@a:\ngain level=0.5\n\n: sine pitch=C4 amp=0.4 >>@a\n\n@b:\ndrop\n@a\ngain level=1\n\n@master:\ngain level=1\n",
        )
        .unwrap();
        let reference = render("sr=8000 ch=2 bpm=120 step=1b\n: sine pitch=C4 amp=0.4\n").unwrap();
        assert_prefix_eq(&out, &reference, 1e-9);
    }

    #[test]
    fn silent_buses_are_not_mixed_into_master() {
        // `@sc` is never defined, so it is a sidechain-only bus; its signal
        // must not reach master.
        let out = render(
            "sr=8000 ch=2 bpm=120 step=1b\n@bass:\n@sc >>s\ngain level=0.5\n\n: sine pitch=C2 amp=0.5 >>@sc\n: sine pitch=C3 amp=0.4 >>@bass\n",
        )
        .unwrap();
        let reference = render("sr=8000 ch=2 bpm=120 step=1b\n: sine pitch=C3 amp=0.2\n").unwrap();
        assert_prefix_eq(&out, &reference, 1e-9);
    }

    #[test]
    fn buses_can_be_read_in_a_pre_bus_section() {
        let out = render(
            "sr=8000 ch=2 bpm=120 step=1b\n: sine pitch=C2 amp=0.5 >>@kick\n\nblk:\n@kick >>k\nosc pitch=$pitch\ngain level=$amp\n\n: blk pitch=C4 amp=0.2\n",
        );
        assert!(out.is_ok(), "{:?}", out.err());
    }

    #[test]
    fn bus_block_rejects_voice_only_syntax() {
        for body in ["bus", "&x", "~e: adsr attack=0s:lin"] {
            let source = format!("sr=8000 ch=2\n@b:\n{body}\ngain level=1\n\n: sine >>@b\n");
            assert!(render(&source).is_err(), "body {body}");
        }
    }

    #[test]
    fn send_is_rejected_before_bus() {
        let err = render("blk:\nosc\nsend to=@dub\n\n: blk\n").unwrap_err();
        assert!(err.message.contains("send"), "{}", err.message);
    }

    #[test]
    fn bus_route_cannot_target_master() {
        let err = render("sr=8000 ch=2\n@master: >>@other\ngain level=1\n\n: sine\n").unwrap_err();
        assert!(err.message.contains("@master"), "{}", err.message);
    }

    #[test]
    fn pre_bus_tap_cannot_satisfy_post_bus_feedback() {
        let err = render(
            "sr=8000 ch=1 bpm=120 step=0.1s\nblk:\nosc pitch=$pitch >x\ngain level=$amp\nbus\n<x\nadd\n\n: blk pitch=A4 amp=0.2\n",
        )
        .unwrap_err();
        assert!(err.message.contains("feedback '<x'"), "{}", err.message);
    }

    #[test]
    fn pre_fader_send_keeps_tail_alive_when_main_is_muted() {
        // Delay rings out at 250 ms; `send to=@wet` sits before `gain level=0`,
        // so the main path is silent while the send tail must still reach `@wet`.
        let out = render(
            "sr=8000 ch=1 bpm=120 step=0.1s\n@wet:\ngain level=1\n\nblk:\nosc pitch=$pitch\ngain level=$amp\nbus tail=1s\ndelay type=stereo time=250ms feedback=0.5 mix=1\nsend to=@wet level=1\ngain level=0\n\n: blk pitch=A4 dur=50ms amp=0.5\n",
        )
        .unwrap();
        // Echo at 250 ms = sample 2000; second bounce at 500 ms = sample 4000.
        assert!(out.samples.len() > 4000, "len was {}", out.samples.len());
        assert!(
            out.samples[2000..2400].iter().any(|s| s.abs() > 1e-2),
            "pre-fader delayed send was cut off"
        );
        assert!(
            out.samples[4000..4400].iter().any(|s| s.abs() > 1e-2),
            "second pre-fader echo was cut off"
        );
    }

    #[test]
    fn bus_path_preserves_logical_duration_of_short_notes() {
        // 0.5 s step with 0.1 s note through `@master:` must preserve the full
        // 0.5 s logical duration (4000 samples at 8 kHz), matching the bus-free path.
        let bus_out = render(
            "sr=8000 ch=1 bpm=120 step=1b\n@master:\ngain level=1\n\n: sine pitch=C4 dur=0.1s amp=0.4\n",
        )
        .unwrap();
        let plain = render("sr=8000 ch=1 bpm=120 step=1b\n: sine pitch=C4 dur=0.1s amp=0.4\n")
            .unwrap();
        assert_eq!(bus_out.samples.len(), 4000);
        assert_eq!(bus_out.samples, plain.samples);
    }

    #[test]
    fn bus_block_scalar_errors_are_eager_even_when_unused() {
        let err = render(
            "sr=8000 ch=1 bpm=120 step=0.1s\n@unused:\ngain level=1/0\n\n: sine pitch=A4 amp=0.2\n",
        )
        .unwrap_err();
        assert!(err.message.contains("division by zero"), "{}", err.message);
        assert_eq!(err.line, Some(2));
    }

    #[test]
    fn empty_bus_before_another_bus_reports_empty_bus_definition() {
        let err = render("sr=8000 ch=1\n@empty:\n\n@next:\ngain level=1\n\n: sine >>@next\n")
            .unwrap_err();
        assert_eq!(err.line, Some(2));
        assert!(
            err.message.contains("empty bus definition"),
            "{}",
            err.message
        );
    }

    #[test]
    fn cyclic_bus_routing_reports_a_line_number() {
        let err = render(
            "sr=8000 ch=1\n@a: >>@b\ngain level=1\n\n@b: >>@a\ngain level=1\n\n: sine >>@a\n",
        )
        .unwrap_err();
        assert!(err.message.contains("cyclic bus routing"), "{}", err.message);
        assert!(err.line.is_some(), "expected a line number on cycle error");
    }
}
