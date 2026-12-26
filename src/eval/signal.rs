//! Resolved signals, runtime signal tracks, slide interpolation, and signal
//! constructor parsers (`env`, `lfo`, `slide`).

use std::collections::HashMap;
use std::sync::Arc;

use crate::dsp::Frame;
use crate::error::{Error, Result};
use crate::eval::command::NoteValues;
use crate::eval::scope::parse_scalar;
use crate::eval::to_sample_index;
use crate::expr::{self, Expr};
use crate::params::{self, db_to_linear, SlotSeq, SlotValue, TimedExpr, TimedValue};
use crate::signal::{
    Curve, EnvelopeMode, EnvelopeRecipe, LfoRecipe, LfoShape, LfoSync, RampRecipe, SlideDir,
    SlideRecipe,
};
use crate::util::exact_int;

/// A signal expression with its signal declarations resolved.
#[derive(Debug)]
pub(crate) enum ResolvedSignal {
    Num(f64),
    Slot(String),
    /// A polyphonic chord literal (absolute MIDI notes or scale degrees).
    Chord(Vec<f64>),
    Env(EnvelopeRecipe),
    Lfo(LfoRecipe),
    Ramp(RampRecipe),
    VoicePitch,
    VoiceAmp,
    /// An intra-block signal tap, reading the mono downmix of `taps[id]`.
    Tap {
        post_bus: bool,
        id: usize,
    },
    /// A `(expr)db` gain conversion: `10^(e / 20)`.
    Db(Box<ResolvedSignal>),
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
    pub(crate) fn slots(&self) -> Vec<String> {
        let mut out = Vec::new();
        self.collect_slots(&mut out);
        out
    }

    fn collect_slots(&self, out: &mut Vec<String>) {
        match self {
            ResolvedSignal::Num(_)
            | ResolvedSignal::Chord(_)
            | ResolvedSignal::Env(_)
            | ResolvedSignal::Lfo(_)
            | ResolvedSignal::Ramp(_)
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
            ResolvedSignal::Db(e) => e.collect_slots(out),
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
    pub(crate) fn has_rest_at(&self, index: usize, slot_map: &HashMap<String, SlotSeq>) -> bool {
        self.slots().iter().any(|name| {
            slot_map
                .get(name)
                .and_then(|seq| seq.value_at(index))
                .is_none()
        })
    }

    /// True when the subtree contains no envelope, lfo, voice binding, tap,
    /// slide, or chord node.
    pub(crate) fn is_pure(&self) -> bool {
        match self {
            ResolvedSignal::Num(_) | ResolvedSignal::Slot(_) => true,
            ResolvedSignal::Chord(_) => false,
            ResolvedSignal::Env(_)
            | ResolvedSignal::Lfo(_)
            | ResolvedSignal::Ramp(_)
            | ResolvedSignal::VoicePitch
            | ResolvedSignal::VoiceAmp
            | ResolvedSignal::Tap { .. }
            | ResolvedSignal::Slide { .. } => false,
            ResolvedSignal::Neg(e) => e.is_pure(),
            ResolvedSignal::Db(e) => e.is_pure(),
            ResolvedSignal::Add(a, b)
            | ResolvedSignal::Sub(a, b)
            | ResolvedSignal::Mul(a, b)
            | ResolvedSignal::Div(a, b) => a.is_pure() && b.is_pure(),
        }
    }

    /// The longest active envelope duration in this signal for voice `gate`.
    pub(crate) fn max_env_duration(&self, gate: f64) -> Option<f64> {
        let mut max: Option<f64> = None;
        self.collect_env_duration(&mut max, gate);
        max
    }

    fn collect_env_duration(&self, max: &mut Option<f64>, gate: f64) {
        match self {
            ResolvedSignal::Env(recipe) => {
                let duration = recipe.duration(gate);
                *max = Some(max.map_or(duration, |value| value.max(duration)));
            }
            ResolvedSignal::Num(_)
            | ResolvedSignal::Slot(_)
            | ResolvedSignal::Chord(_)
            | ResolvedSignal::Lfo(_)
            | ResolvedSignal::Ramp(_)
            | ResolvedSignal::VoicePitch
            | ResolvedSignal::VoiceAmp
            | ResolvedSignal::Tap { .. }
            | ResolvedSignal::Slide { .. } => {}
            ResolvedSignal::Neg(e) => e.collect_env_duration(max, gate),
            ResolvedSignal::Db(e) => e.collect_env_duration(max, gate),
            ResolvedSignal::Add(a, b)
            | ResolvedSignal::Sub(a, b)
            | ResolvedSignal::Mul(a, b)
            | ResolvedSignal::Div(a, b) => {
                a.collect_env_duration(max, gate);
                b.collect_env_duration(max, gate);
            }
        }
    }

    /// Evaluate a pure scalar/slot subtree for one step; `None` is a rest.
    pub(crate) fn eval_scalar(
        &self,
        index: usize,
        slot_map: &HashMap<String, SlotSeq>,
        line: usize,
    ) -> Result<Option<f64>> {
        match self {
            ResolvedSignal::Num(n) => Ok(Some(*n)),
            ResolvedSignal::Slot(name) => Ok(slot_map.get(name).and_then(|seq| seq.at(index))),
            ResolvedSignal::Neg(e) => Ok(e.eval_scalar(index, slot_map, line)?.map(|v| -v)),
            ResolvedSignal::Db(e) => Ok(e
                .eval_scalar(index, slot_map, line)?
                .map(|v| db_to_linear(v, line))
                .transpose()?),
            ResolvedSignal::Add(a, b) => scalar_combine(a, b, index, slot_map, line, |x, y| x + y),
            ResolvedSignal::Sub(a, b) => scalar_combine(a, b, index, slot_map, line, |x, y| x - y),
            ResolvedSignal::Mul(a, b) => scalar_combine(a, b, index, slot_map, line, |x, y| x * y),
            ResolvedSignal::Div(a, b) => {
                let lhs = a.eval_scalar(index, slot_map, line)?;
                let rhs = b.eval_scalar(index, slot_map, line)?;
                if matches!(rhs, Some(0.0)) {
                    return Err(Error::at(line, "division by zero"));
                }
                match (lhs, rhs) {
                    (Some(x), Some(y)) => Ok(Some(x / y)),
                    _ => Ok(None),
                }
            }
            ResolvedSignal::Env(_)
            | ResolvedSignal::Lfo(_)
            | ResolvedSignal::Ramp(_)
            | ResolvedSignal::VoicePitch
            | ResolvedSignal::VoiceAmp
            | ResolvedSignal::Tap { .. }
            | ResolvedSignal::Slide { .. }
            | ResolvedSignal::Chord(_) => {
                unreachable!(
                    "a pure subtree has no envelope, lfo, ramp, voice binding, tap, slide, or chord"
                )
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
    pub(crate) fn validate_scalars_at(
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
            ResolvedSignal::Db(e) => e.validate_scalars_at(index, slot_map, line)?,
            ResolvedSignal::Add(a, b) | ResolvedSignal::Sub(a, b) | ResolvedSignal::Mul(a, b) => {
                a.validate_scalars_at(index, slot_map, line)?;
                b.validate_scalars_at(index, slot_map, line)?;
            }
            ResolvedSignal::Slide { target, .. } => {
                let resolve =
                    |name: &str| match slot_map.get(name).and_then(|seq| seq.value_at(index)) {
                        Some(SlotValue::Scalar(value)) => Some(vec![*value]),
                        Some(SlotValue::Chord(values)) => Some(values.clone()),
                        _ => None,
                    };
                if let Some(values) = expr::eval_voices(target, line, &resolve)? {
                    if values.iter().any(|value| !value.is_finite()) {
                        return Err(Error::at(
                            line,
                            "a slide target produced a non-finite value",
                        ));
                    }
                }
            }
            ResolvedSignal::Env(_)
            | ResolvedSignal::Lfo(_)
            | ResolvedSignal::Ramp(_)
            | ResolvedSignal::VoicePitch
            | ResolvedSignal::VoiceAmp
            | ResolvedSignal::Tap { .. }
            | ResolvedSignal::Chord(_)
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
pub(crate) enum SignalParam {
    Rest,
    Expr(ResolvedSignal),
}

impl SignalParam {
    /// The distinct slot references contained in this parameter, in order.
    pub(crate) fn slots(&self) -> Vec<String> {
        match self {
            SignalParam::Rest => Vec::new(),
            SignalParam::Expr(signal) => signal.slots(),
        }
    }

    /// True when the parameter is a rest at `index`.
    pub(crate) fn has_rest_at(&self, index: usize, slot_map: &HashMap<String, SlotSeq>) -> bool {
        match self {
            SignalParam::Rest => true,
            SignalParam::Expr(signal) => signal.has_rest_at(index, slot_map),
        }
    }

    /// The longest active envelope duration in this parameter for voice `gate`.
    pub(crate) fn max_env_duration(&self, gate: f64) -> Option<f64> {
        match self {
            SignalParam::Rest => None,
            SignalParam::Expr(signal) => signal.max_env_duration(gate),
        }
    }
}

/// A compiled per-voice signal: the runtime form of a [`ResolvedSignal`].
#[derive(Debug)]
pub(crate) enum SignalTrack {
    /// A constant value.
    Const(f64),
    /// Piecewise-constant values at `(sample, value)` breakpoints.
    Scalar(Vec<(usize, f64)>),
    /// Interpolating segments; values outside are held.
    Slide(Vec<Segment>),
    /// An envelope.
    Env(EnvelopeRecipe),
    /// A stateless LFO driven by voice, score, or pattern time.
    Lfo(LfoRecipe),
    /// A ramp interpolation driven by voice, score, or pattern time.
    Ramp(RampRecipe),
    /// The current voice's pitch track.
    VoicePitch,
    /// The current voice's amp track.
    VoiceAmp,
    /// An intra-block tap: the mono downmix `0.5 * (L + R)` of `taps[id]`.
    Tap(usize),
    /// A dB conversion of `inner`: `10^(inner / 20)`.
    Db(Box<SignalTrack>),
    /// Scale-degree mapping: evaluates `inner` as a real scale degree and maps
    /// it piecewise-linearly to MIDI pitch through `offsets` and `root`.
    Degree {
        inner: Box<SignalTrack>,
        root: f64,
        offsets: Arc<[u32]>,
    },
    Neg(Box<SignalTrack>),
    Add(Box<SignalTrack>, Box<SignalTrack>),
    Sub(Box<SignalTrack>, Box<SignalTrack>),
    Mul(Box<SignalTrack>, Box<SignalTrack>),
    Div(Box<SignalTrack>, Box<SignalTrack>),
}

/// Per-voice tracks referenced by `$pitch` / `$amp` inside instrument blocks.
#[derive(Clone, Copy)]
pub(crate) struct VoiceRefs<'a> {
    pub pitch: Option<&'a SignalTrack>,
    pub transpose: Option<&'a SignalTrack>,
    pub amp: Option<&'a SignalTrack>,
    pub gate: f64,
    /// Unison sub-voice pitch offset added to `$pitch`.
    pub pitch_offset: f64,
}

impl VoiceRefs<'_> {
    pub(crate) fn none() -> VoiceRefs<'static> {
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
pub(crate) struct Segment {
    pub start: usize,
    pub end: usize,
    pub from: f64,
    pub to: f64,
    pub curve: Curve,
}

/// Flat per-voice compiled form of a [`SignalTrack`] for fast sample-time
/// evaluation without recursive tree walking or `Result` boxing on the common
/// constant and affine-modulation paths.
#[derive(Debug, Clone, Copy)]
pub(crate) enum FastMod {
    /// Constant value (also mirrored into `const_mods[id]`).
    Const(f64),
    /// `offset + scale * recipe.value(elapsed, gate)`.
    AffineEnv {
        offset: f64,
        scale: f64,
        recipe: EnvelopeRecipe,
    },
    /// `offset + scale * recipe.value(phase + base * freq)`.
    AffineLfo {
        offset: f64,
        scale: f64,
        recipe: LfoRecipe,
    },
    /// `offset + scale * recipe.value(t)`.
    AffineRamp {
        offset: f64,
        scale: f64,
        recipe: RampRecipe,
    },
    /// `offset + scale * mono(taps[id])`.
    AffineTap { offset: f64, scale: f64, id: usize },
    /// General fallback handled by [`SignalTrack::eval`].
    Dynamic,
}

impl FastMod {
    /// Transform `self` by `v -> a * v + b`, returning `Dynamic` if `self` is
    /// already `Dynamic` or if the resulting coefficients are non-finite.
    fn affine(self, a: f64, b: f64) -> FastMod {
        let fin = |x: f64, y: f64| x.is_finite() && y.is_finite();
        match self {
            FastMod::Const(v) => {
                let out = a * v + b;
                if out.is_finite() {
                    FastMod::Const(out)
                } else {
                    FastMod::Dynamic
                }
            }
            FastMod::AffineEnv {
                offset,
                scale,
                recipe,
            } => {
                let (o, s) = (a * offset + b, a * scale);
                if fin(o, s) {
                    FastMod::AffineEnv {
                        offset: o,
                        scale: s,
                        recipe,
                    }
                } else {
                    FastMod::Dynamic
                }
            }
            FastMod::AffineLfo {
                offset,
                scale,
                recipe,
            } => {
                let (o, s) = (a * offset + b, a * scale);
                if fin(o, s) {
                    FastMod::AffineLfo {
                        offset: o,
                        scale: s,
                        recipe,
                    }
                } else {
                    FastMod::Dynamic
                }
            }
            FastMod::AffineRamp {
                offset,
                scale,
                recipe,
            } => {
                let (o, s) = (a * offset + b, a * scale);
                if fin(o, s) {
                    FastMod::AffineRamp {
                        offset: o,
                        scale: s,
                        recipe,
                    }
                } else {
                    FastMod::Dynamic
                }
            }
            FastMod::AffineTap { offset, scale, id } => {
                let (o, s) = (a * offset + b, a * scale);
                if fin(o, s) {
                    FastMod::AffineTap {
                        offset: o,
                        scale: s,
                        id,
                    }
                } else {
                    FastMod::Dynamic
                }
            }
            FastMod::Dynamic => FastMod::Dynamic,
        }
    }
}

impl SignalTrack {
    /// Compile `self` into a flat per-voice [`FastMod`] using the voice's
    /// constant pitch and amplitude (when available).
    ///
    /// Any potentially-failing expression (division by zero, missing voice
    /// reference, non-finite constant, or out-of-range degree) falls back to
    /// [`FastMod::Dynamic`] so runtime error reporting stays identical.
    pub(crate) fn compile_fast(&self, const_pitch: Option<f64>, const_amp: Option<f64>) -> FastMod {
        match self {
            SignalTrack::Const(v) if v.is_finite() => FastMod::Const(*v),
            SignalTrack::VoicePitch => match const_pitch {
                Some(p) if p.is_finite() => FastMod::Const(p),
                _ => FastMod::Dynamic,
            },
            SignalTrack::VoiceAmp => match const_amp {
                Some(a) if a.is_finite() => FastMod::Const(a),
                _ => FastMod::Dynamic,
            },
            SignalTrack::Env(recipe) => FastMod::AffineEnv {
                offset: 0.0,
                scale: 1.0,
                recipe: *recipe,
            },
            SignalTrack::Lfo(recipe) => FastMod::AffineLfo {
                offset: 0.0,
                scale: 1.0,
                recipe: *recipe,
            },
            SignalTrack::Ramp(recipe) => FastMod::AffineRamp {
                offset: 0.0,
                scale: 1.0,
                recipe: *recipe,
            },
            SignalTrack::Tap(id) => FastMod::AffineTap {
                offset: 0.0,
                scale: 1.0,
                id: *id,
            },
            SignalTrack::Db(e) => match e.compile_fast(const_pitch, const_amp) {
                FastMod::Const(v) if v.is_finite() => {
                    let lin = 10f64.powf(v / 20.0);
                    if lin.is_finite() {
                        FastMod::Const(lin)
                    } else {
                        FastMod::Dynamic
                    }
                }
                _ => FastMod::Dynamic,
            },
            SignalTrack::Degree {
                inner,
                root,
                offsets,
            } => match inner.compile_fast(const_pitch, const_amp) {
                FastMod::Const(d) => match crate::scale::degree_f64_to_midi(offsets, *root, d) {
                    Some(midi) if midi.is_finite() => FastMod::Const(midi),
                    _ => FastMod::Dynamic,
                },
                _ => FastMod::Dynamic,
            },
            SignalTrack::Neg(e) => e.compile_fast(const_pitch, const_amp).affine(-1.0, 0.0),
            SignalTrack::Add(a, b) => {
                let fa = a.compile_fast(const_pitch, const_amp);
                let fb = b.compile_fast(const_pitch, const_amp);
                match (fa, fb) {
                    (FastMod::Const(x), y) => y.affine(1.0, x),
                    (x, FastMod::Const(y)) => x.affine(1.0, y),
                    _ => FastMod::Dynamic,
                }
            }
            SignalTrack::Sub(a, b) => {
                let fa = a.compile_fast(const_pitch, const_amp);
                let fb = b.compile_fast(const_pitch, const_amp);
                match (fa, fb) {
                    (x, FastMod::Const(y)) => x.affine(1.0, -y),
                    (FastMod::Const(x), y) => y.affine(-1.0, x),
                    _ => FastMod::Dynamic,
                }
            }
            SignalTrack::Mul(a, b) => {
                let fa = a.compile_fast(const_pitch, const_amp);
                let fb = b.compile_fast(const_pitch, const_amp);
                match (fa, fb) {
                    (FastMod::Const(x), y) => y.affine(x, 0.0),
                    (x, FastMod::Const(y)) => x.affine(y, 0.0),
                    _ => FastMod::Dynamic,
                }
            }
            SignalTrack::Div(a, b) => {
                let fa = a.compile_fast(const_pitch, const_amp);
                let fb = b.compile_fast(const_pitch, const_amp);
                match (fa, fb) {
                    (x, FastMod::Const(y)) if y != 0.0 => x.affine(1.0 / y, 0.0),
                    _ => FastMod::Dynamic,
                }
            }
            SignalTrack::Const(_) | SignalTrack::Scalar(_) | SignalTrack::Slide(_) => {
                FastMod::Dynamic
            }
        }
    }

    /// Evaluate the signal at `sample`, checking every division at runtime.
    ///
    /// `elapsed` is seconds since the voice onset; `score_seconds` is seconds
    /// since the start of the selected render, used by `sync=free` LFOs;
    /// `pattern_seconds` is seconds since the current pattern began, used by
    /// `sync=pattern` LFOs and ramps.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn eval(
        &self,
        sample: usize,
        elapsed: f64,
        score_seconds: f64,
        pattern_seconds: f64,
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
                    LfoSync::Pattern => pattern_seconds,
                };
                recipe.value(recipe.phase + base * recipe.freq)
            }
            SignalTrack::Ramp(recipe) => {
                let t = match recipe.sync {
                    LfoSync::Key => elapsed,
                    LfoSync::Free => score_seconds,
                    LfoSync::Pattern => pattern_seconds,
                };
                recipe.value(t)
            }
            SignalTrack::Tap(id) => taps
                .get(*id)
                .map(|frame| 0.5 * (frame[0] + frame[1]))
                .unwrap_or(0.0),
            SignalTrack::Db(e) => db_to_linear(
                e.eval(
                    sample,
                    elapsed,
                    score_seconds,
                    pattern_seconds,
                    refs,
                    line,
                    taps,
                )?,
                line,
            )?,
            SignalTrack::VoicePitch => {
                let pitch = match refs.pitch {
                    Some(SignalTrack::Const(value)) => *value,
                    Some(track) => track.eval(
                        sample,
                        elapsed,
                        score_seconds,
                        pattern_seconds,
                        refs,
                        line,
                        taps,
                    )?,
                    None => {
                        return Err(Error::at(
                            line,
                            "voice pitch is not available in this context",
                        ))
                    }
                };
                let transpose = match refs.transpose {
                    Some(SignalTrack::Const(value)) => *value,
                    Some(track) => track.eval(
                        sample,
                        elapsed,
                        score_seconds,
                        pattern_seconds,
                        refs,
                        line,
                        taps,
                    )?,
                    None => 0.0,
                };
                pitch + transpose + refs.pitch_offset
            }
            SignalTrack::VoiceAmp => match refs.amp {
                Some(SignalTrack::Const(value)) => *value,
                Some(track) => track.eval(
                    sample,
                    elapsed,
                    score_seconds,
                    pattern_seconds,
                    refs,
                    line,
                    taps,
                )?,
                None => {
                    return Err(Error::at(
                        line,
                        "voice amp is not available in this context",
                    ))
                }
            },
            SignalTrack::Degree {
                inner,
                root,
                offsets,
            } => {
                let degree = inner.eval(
                    sample,
                    elapsed,
                    score_seconds,
                    pattern_seconds,
                    refs,
                    line,
                    taps,
                )?;
                crate::scale::degree_f64_to_midi(offsets, *root, degree).ok_or_else(|| {
                    Error::at(
                        line,
                        "degree must be a finite number within the exactly representable range",
                    )
                })?
            }
            SignalTrack::Neg(e) => -e.eval(
                sample,
                elapsed,
                score_seconds,
                pattern_seconds,
                refs,
                line,
                taps,
            )?,
            SignalTrack::Add(a, b) => {
                a.eval(
                    sample,
                    elapsed,
                    score_seconds,
                    pattern_seconds,
                    refs,
                    line,
                    taps,
                )? + b.eval(
                    sample,
                    elapsed,
                    score_seconds,
                    pattern_seconds,
                    refs,
                    line,
                    taps,
                )?
            }
            SignalTrack::Sub(a, b) => {
                a.eval(
                    sample,
                    elapsed,
                    score_seconds,
                    pattern_seconds,
                    refs,
                    line,
                    taps,
                )? - b.eval(
                    sample,
                    elapsed,
                    score_seconds,
                    pattern_seconds,
                    refs,
                    line,
                    taps,
                )?
            }
            SignalTrack::Mul(a, b) => {
                a.eval(
                    sample,
                    elapsed,
                    score_seconds,
                    pattern_seconds,
                    refs,
                    line,
                    taps,
                )? * b.eval(
                    sample,
                    elapsed,
                    score_seconds,
                    pattern_seconds,
                    refs,
                    line,
                    taps,
                )?
            }
            SignalTrack::Div(a, b) => {
                let denominator = b.eval(
                    sample,
                    elapsed,
                    score_seconds,
                    pattern_seconds,
                    refs,
                    line,
                    taps,
                )?;
                if denominator == 0.0 {
                    return Err(Error::at(line, "division by zero"));
                }
                a.eval(
                    sample,
                    elapsed,
                    score_seconds,
                    pattern_seconds,
                    refs,
                    line,
                    taps,
                )? / denominator
            }
        })
    }

    pub(crate) fn fold_neg(self) -> SignalTrack {
        match self {
            SignalTrack::Const(v) => SignalTrack::Const(-v),
            inner => SignalTrack::Neg(Box::new(inner)),
        }
    }

    /// Fold a dB conversion: a finite constant converts eagerly, otherwise the
    /// runtime `Db` node reports overflow with its line.
    pub(crate) fn fold_db(inner: SignalTrack) -> SignalTrack {
        match inner {
            SignalTrack::Const(v) if v.is_finite() => {
                let lin = 10f64.powf(v / 20.0);
                if lin.is_finite() {
                    SignalTrack::Const(lin)
                } else {
                    SignalTrack::Db(Box::new(SignalTrack::Const(v)))
                }
            }
            other => SignalTrack::Db(Box::new(other)),
        }
    }

    pub(crate) fn fold_add(self, rhs: SignalTrack) -> SignalTrack {
        match (self, rhs) {
            (SignalTrack::Const(x), SignalTrack::Const(y)) => SignalTrack::Const(x + y),
            (x, SignalTrack::Const(0.0)) => x,
            (SignalTrack::Const(0.0), y) => y,
            (a, b) => SignalTrack::Add(Box::new(a), Box::new(b)),
        }
    }

    pub(crate) fn fold_sub(self, rhs: SignalTrack) -> SignalTrack {
        match (self, rhs) {
            (SignalTrack::Const(x), SignalTrack::Const(y)) => SignalTrack::Const(x - y),
            (x, SignalTrack::Const(0.0)) => x,
            (a, b) => SignalTrack::Sub(Box::new(a), Box::new(b)),
        }
    }

    pub(crate) fn fold_mul(self, rhs: SignalTrack) -> SignalTrack {
        match (self, rhs) {
            (SignalTrack::Const(x), SignalTrack::Const(y)) => SignalTrack::Const(x * y),
            (x, SignalTrack::Const(1.0)) => x,
            (SignalTrack::Const(1.0), y) => y,
            (a, b) => SignalTrack::Mul(Box::new(a), Box::new(b)),
        }
    }

    pub(crate) fn fold_div(self, rhs: SignalTrack) -> SignalTrack {
        match (self, rhs) {
            (SignalTrack::Const(x), SignalTrack::Const(y)) if y != 0.0 => SignalTrack::Const(x / y),
            (x, SignalTrack::Const(1.0)) => x,
            (a, b) => SignalTrack::Div(Box::new(a), Box::new(b)),
        }
    }
}

/// The value of a piecewise-constant track at `sample`.
pub(super) fn scalar_at(points: &[(usize, f64)], sample: usize) -> f64 {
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
pub(super) fn slide_at(segments: &[Segment], sample: usize) -> f64 {
    if segments.is_empty() {
        return 0.0;
    }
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
    segments.last().map(|s| s.to).unwrap_or(0.0)
}

/// Build an interpolating slide track from a tie group.
///
/// `targets[i]` is the slide target for `group[i]`; `None` holds the preceding
/// target (a rest in the containing parameter).
#[allow(clippy::too_many_arguments)]
pub(crate) fn slide_track(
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

    // Collect active slide transitions, skipping pure `-` sustain holds
    // (`auto_tie && !explicit_tie && target == current`) so slides across
    // sustained notes (`[C4 - - - G4 - - -]` with `tie=0000 1000`) measure
    // available time across the full sustained span rather than one step.
    let mut transitions: Vec<(usize, f64)> = Vec::new();
    let mut tracked = current;
    for (position, &index) in group.iter().enumerate().skip(1) {
        let Some(target) = targets[position] else {
            continue;
        };
        let note = &notes[index];
        if note.auto_tie && !note.explicit_tie && target == tracked {
            continue;
        }
        transitions.push((index, target));
        tracked = target;
    }

    if transitions.is_empty() {
        return Ok(SignalTrack::Const(current));
    }

    let mut previous_onset = notes[group[0]].onset_seconds;
    for (t_pos, &(index, target)) in transitions.iter().enumerate() {
        let note = &notes[index];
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
                let limit = match transitions.get(t_pos + 1) {
                    Some(&(next_index, _)) => notes[next_index].onset_seconds,
                    None => gate_seconds,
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
        previous_onset = note.onset_seconds;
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
    if segments.is_empty() {
        Ok(SignalTrack::Const(current))
    } else {
        Ok(SignalTrack::Slide(segments))
    }
}

/// Build runtime tracks for a post-bus section's resolved modulatable
/// parameters. Post-bus expressions may reference only literals, LFOs, ramps,
/// post-bus taps, and arithmetic over them.
pub(crate) fn build_post_bus_tracks(signals: &[ResolvedSignal]) -> Vec<SignalTrack> {
    signals.iter().map(build_post_bus_track).collect()
}

fn build_post_bus_track(signal: &ResolvedSignal) -> SignalTrack {
    match signal {
        ResolvedSignal::Num(value) => SignalTrack::Const(*value),
        ResolvedSignal::Lfo(recipe) => SignalTrack::Lfo(*recipe),
        ResolvedSignal::Ramp(recipe) => SignalTrack::Ramp(*recipe),
        ResolvedSignal::Tap { id, .. } => SignalTrack::Tap(*id),
        ResolvedSignal::Neg(e) => build_post_bus_track(e).fold_neg(),
        ResolvedSignal::Db(e) => SignalTrack::fold_db(build_post_bus_track(e)),
        ResolvedSignal::Add(a, b) => build_post_bus_track(a).fold_add(build_post_bus_track(b)),
        ResolvedSignal::Sub(a, b) => build_post_bus_track(a).fold_sub(build_post_bus_track(b)),
        ResolvedSignal::Mul(a, b) => build_post_bus_track(a).fold_mul(build_post_bus_track(b)),
        ResolvedSignal::Div(a, b) => build_post_bus_track(a).fold_div(build_post_bus_track(b)),
        // Slots, envelopes, slides, and voice bindings are rejected at compile
        // time in post-bus sections; a constant keeps this total.
        _ => SignalTrack::Const(0.0),
    }
}

/// Collect envelope durations reachable through signal taps.
///
/// SSA tap slots are written strictly top-to-bottom, so resolving a tap to the
/// sources stored at its write cannot cycle.
pub(crate) fn collect_env_duration_with_taps(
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
        ResolvedSignal::Db(e) => {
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
        | ResolvedSignal::Chord(_)
        | ResolvedSignal::Lfo(_)
        | ResolvedSignal::Ramp(_)
        | ResolvedSignal::VoicePitch
        | ResolvedSignal::Slide { .. } => {}
    }
}

/// True when a signal uses syntax that is forbidden in post-bus parameters.
pub(crate) fn uses_post_forbidden(signal: &ResolvedSignal) -> bool {
    match signal {
        ResolvedSignal::Slot(_)
        | ResolvedSignal::Env(_)
        | ResolvedSignal::Slide { .. }
        | ResolvedSignal::VoicePitch
        | ResolvedSignal::VoiceAmp => true,
        ResolvedSignal::Tap { post_bus, .. } => !post_bus,
        ResolvedSignal::Neg(e) => uses_post_forbidden(e),
        ResolvedSignal::Db(e) => uses_post_forbidden(e),
        ResolvedSignal::Add(a, b)
        | ResolvedSignal::Sub(a, b)
        | ResolvedSignal::Mul(a, b)
        | ResolvedSignal::Div(a, b) => uses_post_forbidden(a) || uses_post_forbidden(b),
        _ => false,
    }
}

// --- Signal constructor parsers ---

/// Parse an `lfo` declaration's arguments into a recipe.
pub(crate) fn parse_lfo<'a>(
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
    let mut pw: Option<f64> = None;
    for token in tokens {
        let (name, value) = token
            .split_once('=')
            .ok_or_else(|| Error::at(line, format!("expected NAME=VALUE, found '{}'", token)))?;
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
                phase = Some(lfo_scalar_value(value, line)?);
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
                seed = Some(lfo_int_value(value, line)?);
            }
            "pw" => {
                if pw.is_some() {
                    return Err(Error::at(line, "duplicate lfo parameter 'pw'"));
                }
                let value = lfo_scalar_value(value, line)?;
                if !value.is_finite() {
                    return Err(Error::at(line, "lfo pw must be a finite number"));
                }
                pw = Some(value);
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
            let value = eval_lfo_slot_free(&expr, line)?;
            if !(value.is_finite() && value > 0.0) {
                return Err(Error::at(
                    line,
                    "lfo rate must be a finite positive frequency",
                ));
            }
            value
        }
        (None, Some(value)) => {
            let seconds = params::parse_duration_seconds(value, line, bpm)?;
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
        pw: pw.unwrap_or(0.5),
    })
}

fn lfo_scalar_value(source: &str, line: usize) -> Result<f64> {
    let expr = expr::parse_expr(source, line)?;
    if !expr.slots().is_empty() {
        return Err(Error::at(
            line,
            "an lfo argument cannot reference a sequence",
        ));
    }
    eval_lfo_slot_free(&expr, line)
}

fn eval_lfo_slot_free(expr: &Expr, line: usize) -> Result<f64> {
    expr::eval(expr, line, &|_| None)?
        .ok_or_else(|| Error::at(line, "an lfo argument must not be a rest"))
}

fn lfo_int_value(source: &str, line: usize) -> Result<i64> {
    let value = lfo_scalar_value(source, line)?;
    exact_int(value).ok_or_else(|| Error::at(line, "lfo seed must be an exact integer"))
}

/// Parse a `ramp` declaration's arguments into a recipe.
///
/// `dur=<duration>[:<curve>]` is required; `from`, `to`, and
/// `sync=key|pattern|free` are optional (`from` defaults to `0.0`, `to` to
/// `1.0`, and `sync` to `pattern`).
pub(crate) fn parse_ramp<'a>(
    tokens: impl Iterator<Item = &'a str>,
    line: usize,
    bpm: f64,
) -> Result<RampRecipe> {
    let mut dur: Option<(f64, Curve)> = None;
    let mut from: Option<f64> = None;
    let mut to: Option<f64> = None;
    let mut sync: Option<LfoSync> = None;
    for token in tokens {
        let (name, value) = token
            .split_once('=')
            .ok_or_else(|| Error::at(line, format!("expected NAME=VALUE, found '{}'", token)))?;
        match name {
            "dur" => {
                if dur.is_some() {
                    return Err(Error::at(line, "duplicate ramp parameter 'dur'"));
                }
                let (expr, curve) = params::parse_duration_curve(value, line)?;
                let seconds = match params::eval_timed(&expr, line, bpm, &|_| None)? {
                    Some(TimedValue::Dur(seconds)) => seconds,
                    Some(TimedValue::Num(_)) => {
                        return Err(Error::at(
                            line,
                            "ramp dur must be a duration with a 'b', 's', or 'ms' unit",
                        ))
                    }
                    None => return Err(Error::at(line, "ramp dur must not be a rest")),
                };
                if !(seconds.is_finite() && seconds > 0.0) {
                    return Err(Error::at(
                        line,
                        "ramp dur must be a finite positive duration",
                    ));
                }
                dur = Some((seconds, curve));
            }
            "from" => {
                if from.is_some() {
                    return Err(Error::at(line, "duplicate ramp parameter 'from'"));
                }
                let value = lfo_scalar_value(value, line)?;
                if !value.is_finite() {
                    return Err(Error::at(line, "ramp from must be finite"));
                }
                from = Some(value);
            }
            "to" => {
                if to.is_some() {
                    return Err(Error::at(line, "duplicate ramp parameter 'to'"));
                }
                let value = lfo_scalar_value(value, line)?;
                if !value.is_finite() {
                    return Err(Error::at(line, "ramp to must be finite"));
                }
                to = Some(value);
            }
            "sync" => {
                if sync.is_some() {
                    return Err(Error::at(line, "duplicate ramp parameter 'sync'"));
                }
                sync = Some(LfoSync::parse(value, line)?);
            }
            other => {
                return Err(Error::at(
                    line,
                    format!("unknown ramp parameter '{}'", other),
                ))
            }
        }
    }
    let (dur, curve) = dur.ok_or_else(|| Error::at(line, "ramp requires a dur parameter"))?;
    Ok(RampRecipe {
        dur,
        curve,
        from: from.unwrap_or(0.0),
        to: to.unwrap_or(1.0),
        sync: sync.unwrap_or(LfoSync::Pattern),
    })
}

/// Parse an `env` (or `adsr` alias) declaration's arguments into a recipe.
pub(crate) fn parse_env<'a>(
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
        let (name, value) = token
            .split_once('=')
            .ok_or_else(|| Error::at(line, format!("expected NAME=VALUE, found '{}'", token)))?;
        match name {
            "attack" => {
                if attack.is_some() {
                    return Err(Error::at(line, "duplicate env parameter 'attack'"));
                }
                attack = Some(curve_duration(value, line, bpm)?);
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
                hold = Some(const_duration_value(&expr, line, bpm)?);
            }
            "decay" => {
                if decay.is_some() {
                    return Err(Error::at(line, "duplicate env parameter 'decay'"));
                }
                decay = Some(curve_duration(value, line, bpm)?);
            }
            "sustain" => {
                if sustain.is_some() {
                    return Err(Error::at(line, "duplicate env parameter 'sustain'"));
                }
                sustain = Some(parse_scalar(value, line)?);
            }
            "release" => {
                if release.is_some() {
                    return Err(Error::at(line, "duplicate env parameter 'release'"));
                }
                release = Some(curve_duration(value, line, bpm)?);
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
    if !(has_attack || has_hold || has_decay || has_sustain || has_release) {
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
        let (release, release_curve) = release.unwrap();
        EnvelopeMode::Gated {
            sustain: 1.0,
            release,
            release_curve,
        }
    } else if has_sustain {
        let (release, release_curve) = release.unwrap_or((0.0, Curve::Lin));
        EnvelopeMode::Gated {
            sustain: sustain.unwrap(),
            release,
            release_curve,
        }
    } else {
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

/// Parse a `slide` declaration's arguments into a recipe.
pub(crate) fn parse_slide<'a>(
    tokens: impl Iterator<Item = &'a str>,
    line: usize,
    bpm: f64,
) -> Result<SlideRecipe> {
    let mut duration = None;
    for token in tokens {
        let (name, value) = token
            .split_once('=')
            .ok_or_else(|| Error::at(line, format!("expected NAME=VALUE, found '{}'", token)))?;
        if name == "dur" {
            duration = Some(curve_duration(value, line, bpm)?);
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

fn curve_duration(value: &str, line: usize, bpm: f64) -> Result<(f64, Curve)> {
    let (expr, curve) = params::parse_duration_curve(value, line)?;
    Ok((const_duration_value(&expr, line, bpm)?, curve))
}

fn const_duration_value(expr: &TimedExpr, line: usize, bpm: f64) -> Result<f64> {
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
