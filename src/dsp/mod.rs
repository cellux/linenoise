//! Pure, allocation-light DSP building blocks used by stack instrument blocks.
//!
//! Each synthesis building block lives in its own module and implements the
//! [`DspSpec`] (compiled, immutable blueprint) and [`DspProcessor`] (stateful
//! per-voice / per-bus instance) traits. The modules know nothing about the
//! score language: compile-time parameter resolution and per-sample modulation
//! evaluation are injected via [`CompileCtx`] and [`ProcessCtx`].
//!
//! Stereo frames are `[f64; 2]`; a mono signal is written identically to both
//! channels by its caller.

use std::collections::HashMap;
use std::fmt;

use crate::error::{Error, Result};

pub mod chorus;
pub mod compress;
pub mod crush;
pub mod delay;
pub mod distort;
pub mod eq;
pub mod filter;
pub mod follow;
pub mod lfo;
pub mod osc;
pub mod pan;
pub mod phaser;
pub mod ringmod;
pub mod sh;
pub mod slew;

/// One stereo sample frame.
pub type Frame = [f64; 2];

/// Index of a compiled modulatable signal inside a block section's mod table.
pub type ModId = usize;

/// How a synthesis block transforms the compile-time abstract envelope-source
/// stack used for voice-lifetime propagation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnvEffect {
    /// Unary processor `( a -- out )`: preserves the top frame's env sources.
    Preserve,
    /// Generator `( -- out )`: pushes an empty env-source set.
    PushEmpty,
    /// Generator consuming one input `( mod -- out )`: pops one frame and
    /// pushes an empty env-source set.
    ReplaceEmpty,
    /// Binary combiner `( a b -- out )`: pops two frames and pushes the union
    /// of their env sources.
    MergeTwo,
}

/// Compile-time context provided by the block compiler to a block's `compile`
/// function.
pub trait CompileCtx {
    /// Sample rate in Hz.
    fn sample_rate(&self) -> f64;
    /// Effective tempo in beats per minute.
    fn bpm(&self) -> f64;
    /// True when compiling after `bus` or inside a `@NAME:` bus block.
    fn in_post(&self) -> bool;
    /// Index of the node about to be emitted (used for deterministic seeding).
    fn node_index(&self) -> u64;
    /// Verify that at least `need` frames are currently on the stack.
    fn require_stack(&self, need: i64, line: usize, name: &str) -> Result<()>;
    /// Expand a parameter value that must not contain tap or voice sentinels.
    fn expand_plain(&self, value: &str, line: usize) -> Result<String>;
    /// Parse an already-expanded scalar expression.
    fn parse_scalar(&self, expanded: &str, line: usize) -> Result<f64>;
    /// Expand and evaluate a scalar expression.
    fn scalar(&self, value: &str, line: usize) -> Result<f64>;
    /// Expand and evaluate an exact integer expression.
    fn integer(&self, value: &str, line: usize) -> Result<i64>;
    /// Expand and evaluate a duration expression to seconds.
    fn duration(&self, value: &str, line: usize) -> Result<f64>;
    /// Compile a modulatable signal expression and register it, returning its
    /// [`ModId`].
    fn mod_signal(&mut self, value: &str, line: usize, allow_notes: bool) -> Result<ModId>;
    /// Register a constant modulatable signal, returning its [`ModId`].
    fn const_mod(&mut self, value: f64) -> ModId;
    /// Register the default `$pitch` binding for an omitted oscillator pitch.
    fn default_voice_pitch(&mut self, line: usize) -> Result<ModId>;
}

/// Context passed when instantiating a [`DspProcessor`] from a [`DspSpec`].
#[derive(Debug, Clone, Copy)]
pub struct InstanceCtx {
    pub sr: f64,
    pub voice_index: u64,
    pub unison_index: u64,
    pub phase_offset: f64,
}

/// Dynamic fallback evaluator used by [`ProcessCtx`] for time-varying
/// parameters and voice pitch.
pub trait ModEval {
    /// Evaluate a non-constant modulatable parameter at the current sample.
    fn eval_mod(&self, id: ModId, line: usize) -> Result<f64>;
    /// Evaluate the current voice pitch (MIDI note + transpose + unison).
    fn voice_pitch(&self, line: usize) -> Result<f64>;
}

/// Sample-time evaluation context passed to [`DspProcessor::process`].
///
/// Constant parameters are stored in `const_mods` (with `f64::NAN` as a
/// sentinel for dynamic tracks) so the common case resolves with a single
/// inline load and no virtual dispatch.
pub struct ProcessCtx<'a> {
    sr: f64,
    const_mods: &'a [f64],
    eval: &'a dyn ModEval,
}

impl<'a> ProcessCtx<'a> {
    #[inline]
    pub fn new(sr: f64, const_mods: &'a [f64], eval: &'a dyn ModEval) -> Self {
        ProcessCtx {
            sr,
            const_mods,
            eval,
        }
    }

    /// Sample rate in Hz.
    #[inline(always)]
    pub fn sample_rate(&self) -> f64 {
        self.sr
    }

    /// Evaluate a compiled modulatable parameter at the current sample.
    #[inline(always)]
    pub fn eval_mod(&self, id: ModId, line: usize) -> Result<f64> {
        let value = self.const_mods[id];
        if !value.is_nan() {
            return Ok(value);
        }
        self.eval.eval_mod(id, line)
    }

    /// Evaluate the current voice pitch (MIDI note + transpose + unison).
    #[inline]
    pub fn voice_pitch(&self, line: usize) -> Result<f64> {
        self.eval.voice_pitch(line)
    }
}

/// A compiled, immutable synthesis building block stored in a block template.
pub trait DspSpec: fmt::Debug + Send + Sync {
    /// Stack frames required and net depth change: `(need, delta)`.
    fn stack_effect(&self) -> (i64, i64) {
        (1, 0)
    }

    /// How this block transforms the compile-time envelope-source stack.
    fn env_effect(&self) -> EnvEffect {
        EnvEffect::Preserve
    }

    /// Maximum internal delay length in samples (used to size post-bus tail
    /// silence detection).
    fn tail_delay_samples(&self) -> usize {
        0
    }

    /// Instantiate fresh per-voice or per-bus runtime state.
    fn instantiate(&self, ctx: &InstanceCtx) -> Box<dyn DspProcessor>;
}

/// A stateful per-voice or per-bus DSP processor executed once per sample.
pub trait DspProcessor: Send {
    /// Consume input frame(s) from `stack`, process one sample, and push any
    /// output frame(s).
    fn process(&mut self, stack: &mut Vec<Frame>, ctx: &ProcessCtx) -> Result<()>;
}

type CompileFn = fn(&[(String, String)], usize, &mut dyn CompileCtx) -> Result<Box<dyn DspSpec>>;

/// Exhaustive registry of built-in synthesis building blocks.
const BLOCKS: &[(&str, CompileFn)] = &[
    ("osc", osc::compile),
    ("filter", filter::compile),
    ("distort", distort::compile),
    ("crush", crush::compile),
    ("phaser", phaser::compile),
    ("ringmod", ringmod::compile),
    ("compress", compress::compile),
    ("eq", eq::compile),
    ("pan", pan::compile),
    ("delay", delay::compile),
    ("chorus", chorus::compile),
    ("lfo", lfo::compile),
    ("slew", slew::compile),
    ("sh", sh::compile),
    ("follow", follow::compile),
];

/// Compile a named synthesis building block, returning `None` if `word` is not
/// a registered synthesis block.
pub fn compile_block(
    word: &str,
    params: &[(String, String)],
    line: usize,
    ctx: &mut dyn CompileCtx,
) -> Option<Result<Box<dyn DspSpec>>> {
    BLOCKS
        .iter()
        .find(|&&(name, _)| name == word)
        .map(|&(_, compile)| compile(params, line, ctx))
}

// --- Shared parameter and DSP primitives ---

/// Collect `NAME=VALUE` parameters into a map, rejecting duplicates and any
/// name outside `allowed`.
pub fn collect_params<'p>(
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

/// Compile a modulatable parameter if present in `map`, or register `default`.
pub fn mod_or_default(
    ctx: &mut dyn CompileCtx,
    map: &HashMap<&str, &str>,
    key: &str,
    default: f64,
    line: usize,
    allow_notes: bool,
) -> Result<ModId> {
    match map.get(key) {
        Some(value) => ctx.mod_signal(value, line, allow_notes),
        None => Ok(ctx.const_mod(default)),
    }
}

/// Pop the top stereo frame from the DSP stack.
#[inline]
pub fn pop_frame(stack: &mut Vec<Frame>, line: usize) -> Result<Frame> {
    stack
        .pop()
        .ok_or_else(|| Error::at(line, "stack underflow"))
}

/// Sum two frames.
pub fn frame_add(a: Frame, b: Frame) -> Frame {
    [a[0] + b[0], a[1] + b[1]]
}

/// Scale a frame by a scalar.
pub fn frame_scale(a: Frame, scale: f64) -> Frame {
    [a[0] * scale, a[1] * scale]
}

/// Continuous saturation used by the filter and distortion effects.
///
/// `saturate(x, d)` is the identity at `d = 0` and `tanh(8d·x)/tanh(8d)`
/// otherwise, so it is C^∞ continuous in `d`.
pub fn saturate(x: f64, d: f64) -> f64 {
    let a = 8.0 * d;
    if a < 1e-6 {
        x
    } else {
        (a * x).tanh() / a.tanh()
    }
}

/// Apply [`saturate`] to both channels of a stereo frame, computing `a.tanh()` once.
pub fn saturate_frame(frame: Frame, d: f64) -> Frame {
    let a = 8.0 * d;
    if a < 1e-6 {
        frame
    } else {
        let inv = 1.0 / a.tanh();
        [(a * frame[0]).tanh() * inv, (a * frame[1]).tanh() * inv]
    }
}

/// Unity-preserving stereo balance gains for position `pos` in `[-1, 1]`.
pub fn balance(pos: f64) -> (f64, f64) {
    const SQRT_2: f64 = std::f64::consts::SQRT_2;
    let theta = (pos.clamp(-1.0, 1.0) + 1.0) * (std::f64::consts::PI / 4.0);
    (
        (theta.cos() * SQRT_2).min(1.0),
        (theta.sin() * SQRT_2).min(1.0),
    )
}

/// One-pole smoothing coefficient for a time constant `d` seconds at `sr`.
///
/// `smoothing_coeff(d, sr) = if d == 0.0 { 0.0 } else { exp(-1 / (d * sr)) }`,
/// shared by `compress`, `slew`, and `follow`. A zero time constant yields an
/// exact identity.
pub fn smoothing_coeff(d: f64, sr: f64) -> f64 {
    if d == 0.0 {
        0.0
    } else {
        (-1.0 / (d * sr)).exp()
    }
}

/// Linearly interpolated stereo ring buffer shared by [`delay::Delay`] and
/// [`chorus::Chorus`].
#[derive(Debug, Clone)]
pub(crate) struct DelayLine {
    buf: [Vec<f64>; 2],
    write: usize,
}

impl DelayLine {
    pub(crate) fn new(capacity: usize) -> Self {
        DelayLine {
            buf: [vec![0.0; capacity], vec![0.0; capacity]],
            write: 0,
        }
    }

    #[inline]
    pub(crate) fn read(&self, channel: usize, delay: f64) -> f64 {
        let capacity = self.buf[channel].len();
        let cap = capacity as f64;
        let mut read = self.write as f64 - delay;
        if read < 0.0 {
            read += cap;
            if read < 0.0 {
                read = read.rem_euclid(cap);
            }
        }
        let base = read.floor() as usize;
        let frac = read - base as f64;
        let a = self.buf[channel][base % capacity];
        let b = self.buf[channel][(base + 1) % capacity];
        a + (b - a) * frac
    }

    #[inline]
    pub(crate) fn write(&mut self, frame: Frame) {
        let capacity = self.buf[0].len();
        self.buf[0][self.write] = frame[0];
        self.buf[1][self.write] = frame[1];
        self.write = (self.write + 1) % capacity;
    }
}

/// One-pole cut-only tilt tone filter shared by [`eq::Eq`] and [`delay::Delay`].
#[derive(Debug, Clone)]
pub(crate) struct TiltTone {
    alpha: f64,
    lp: [f64; 2],
}

impl TiltTone {
    pub(crate) fn new(sr: f64) -> Self {
        let fc = 1000.0f64.min(0.4 * sr);
        let alpha = 1.0 - (-std::f64::consts::TAU * fc / sr).exp();
        TiltTone {
            alpha,
            lp: [0.0; 2],
        }
    }

    #[inline]
    pub(crate) fn process(&mut self, input: Frame, tone: f64) -> Frame {
        let t = tone.clamp(-1.0, 1.0);
        let alpha = self.alpha;
        let mut out = [0.0; 2];
        for channel in 0..2 {
            let x = input[channel];
            self.lp[channel] += alpha * (x - self.lp[channel]);
            let hp = x - self.lp[channel];
            out[channel] = self.lp[channel] * (1.0 - t.max(0.0)) + hp * (1.0 + t.min(0.0));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saturate_is_continuous_at_zero() {
        assert!((saturate(0.3, 0.0) - 0.3).abs() < 1e-12);
        assert!((saturate(0.3, 1e-7) - 0.3).abs() < 1e-6);
        assert!((saturate(10.0, 1.0) - 1.0).abs() < 1e-6);
        assert!((saturate(-10.0, 1.0) + 1.0).abs() < 1e-6);
    }

    #[test]
    fn frame_helpers() {
        assert_eq!(frame_add([1.0, 2.0], [3.0, 4.0]), [4.0, 6.0]);
        assert_eq!(frame_scale([1.0, -2.0], 0.5), [0.5, -1.0]);
    }

    #[test]
    fn balance_is_unity_preserving() {
        assert!((balance(-1.0).0 - 1.0).abs() < 1e-9 && balance(-1.0).1.abs() < 1e-9);
        assert!(balance(1.0).0.abs() < 1e-9 && (balance(1.0).1 - 1.0).abs() < 1e-9);
        let (l, r) = balance(0.0);
        assert!((l - 1.0).abs() < 1e-9 && (r - 1.0).abs() < 1e-9);
        for pos in [-1.0, -0.3, 0.0, 0.7, 1.0] {
            let (l, r) = balance(pos);
            assert!(l <= 1.0 && r <= 1.0);
        }
    }
}
