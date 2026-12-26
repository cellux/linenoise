//! Time-varying signals: curves, envelopes, and slides.
//!
//! A signal is a recipe that produces a value as a function of time. The
//! constructors are `env` (with `adsr` as its exact alias), `lfo`, and `slide`,
//! all built on a small extensible [`Curve`] type. Signal recipes are parsed
//! once per command preparation with the current dynamic scope resolved, then
//! instantiated independently for each voice so voices never share envelope or
//! slide state.

use crate::error::{Error, Result};

/// A normalized interpolation curve over `t` in `[0, 1]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Curve {
    /// Linear interpolation: `p(t) = t`.
    Lin,
    /// Endpoint-safe ease-out with a fixed shape parameter `k = 5`.
    Exp,
    /// Endpoint-safe ease-in: the exact mirror of [`Curve::Exp`].
    In,
    /// Smooth cosine S-curve (ease-in-out): slow start, fast middle, slow end.
    S,
}

impl Curve {
    /// Parse a curve modifier name.
    pub fn parse(name: &str, line: usize) -> Result<Curve> {
        match name {
            "lin" => Ok(Curve::Lin),
            "exp" => Ok(Curve::Exp),
            "in" => Ok(Curve::In),
            "s" => Ok(Curve::S),
            _ => Err(Error::at(line, format!("unknown curve '{}'", name))),
        }
    }

    /// Evaluate the curve at `t`, clamped to `[0, 1]`.
    ///
    /// `Exp` is `(1 - e^(-5t)) / (1 - e^(-5))`, which reaches exact endpoints
    /// including zero and needs no nonzero endpoint. `In` is its exact mirror,
    /// and `S` is the smooth cosine S-curve.
    pub fn eval(self, t: f64) -> f64 {
        // `1.0 - (-5.0_f64).exp()`
        const EXP_DENOM: f64 = 0.9932620530009145;
        let t = t.clamp(0.0, 1.0);
        match self {
            Curve::Lin => t,
            Curve::Exp => (1.0 - (-5.0f64 * t).exp()) / EXP_DENOM,
            Curve::In => 1.0 - Curve::Exp.eval(1.0 - t),
            Curve::S => 0.5 * (1.0 - (std::f64::consts::PI * t).cos()),
        }
    }
}

/// How an envelope responds to its voice gate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EnvelopeMode {
    /// Holds `sustain` until `gate`, then releases over `release`.
    Gated {
        sustain: f64,
        release: f64,
        release_curve: Curve,
    },
    /// Runs `attack -> hold -> decay` (`0 -> 1 -> 1 -> 0`) ignoring `gate`.
    OneShot,
}

/// A parsed envelope recipe.
///
/// Segment durations are absolute seconds. The shared prefix is `0 -> 1`
/// during attack and flat `1.0` during hold; what follows depends on the mode.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EnvelopeRecipe {
    pub attack: f64,
    pub attack_curve: Curve,
    pub hold: f64,
    pub decay: f64,
    pub decay_curve: Curve,
    pub mode: EnvelopeMode,
}

impl EnvelopeRecipe {
    /// Envelope value `t` seconds after the voice onset, releasing at `gate`.
    ///
    /// A [`EnvelopeMode::OneShot`] envelope ignores `gate` and runs its full
    /// `attack -> hold -> decay`. A [`EnvelopeMode::Gated`] envelope holds its
    /// sustain level until `gate`, then releases from the current value; when
    /// the gate closes during attack, hold, or decay, release begins
    /// immediately from the level reached at `t = gate`.
    pub fn value(&self, t: f64, gate: f64) -> f64 {
        match self.mode {
            EnvelopeMode::OneShot => self.before_release(t, 0.0),
            EnvelopeMode::Gated {
                sustain,
                release,
                release_curve,
            } => {
                if t < gate {
                    return self.before_release(t, sustain);
                }
                let start = self.before_release(gate, sustain);
                if release <= 0.0 {
                    return 0.0;
                }
                let progress = (t - gate) / release;
                if progress >= 1.0 {
                    return 0.0;
                }
                start + (0.0 - start) * release_curve.eval(progress)
            }
        }
    }

    /// The value at `t` seconds after onset before the release begins,
    /// interpolating from `1.0` down to `target` during decay.
    fn before_release(&self, t: f64, target: f64) -> f64 {
        if t < 0.0 {
            return 0.0;
        }
        if self.attack > 0.0 && t < self.attack {
            return self.attack_curve.eval(t / self.attack);
        }
        let after_attack = t - self.attack;
        if self.hold > 0.0 && after_attack < self.hold {
            return 1.0;
        }
        let after_hold = after_attack - self.hold;
        if self.decay > 0.0 && after_hold < self.decay {
            return 1.0 + (target - 1.0) * self.decay_curve.eval(after_hold / self.decay);
        }
        target
    }

    /// Evaluate `offset + scale * self.value(t, gate)` over a uniform block
    /// `t_i = (base_sample + i) * inv_sr`, fast-pathing constant sustain/tail
    /// spans and exponential segments with a geometric progression.
    #[inline]
    pub fn eval_affine_block(
        &self,
        out: &mut [f64],
        base_sample: usize,
        inv_sr: f64,
        gate: f64,
        offset: f64,
        scale: f64,
    ) {
        const EXP_DENOM: f64 = 0.9932620530009145;
        let len = out.len();
        if len == 0 {
            return;
        }
        let t0 = base_sample as f64 * inv_sr;
        let t_last = (base_sample + len - 1) as f64 * inv_sr;
        let ah = self.attack + self.hold;
        let ahd = ah + self.decay;

        match self.mode {
            EnvelopeMode::OneShot => {
                if t0 >= ahd {
                    out.fill(offset);
                    return;
                }
                if self.decay > 0.0 && self.decay_curve == Curve::Exp && t0 >= ah && t_last < ahd {
                    let inv_d = 1.0 / self.decay;
                    let mut e = (-5.0 * (t0 - ah) * inv_d).exp();
                    let step_mul = (-5.0 * inv_sr * inv_d).exp();
                    let k = scale / EXP_DENOM;
                    let base_val = offset + scale * (1.0 - 1.0 / EXP_DENOM);
                    for dst in out {
                        *dst = base_val + k * e;
                        e *= step_mul;
                    }
                    return;
                }
            }
            EnvelopeMode::Gated {
                sustain,
                release,
                release_curve,
            } => {
                if t0 >= gate + release {
                    out.fill(offset);
                    return;
                }
                if t0 >= ahd && t_last < gate {
                    out.fill(offset + scale * sustain);
                    return;
                }
                if self.attack > 0.0
                    && self.attack_curve == Curve::In
                    && t_last < self.attack
                    && t_last < gate
                {
                    let inv_a = 1.0 / self.attack;
                    let mut e = (-5.0 * (1.0 - t0 * inv_a)).exp();
                    let step_mul = (5.0 * inv_sr * inv_a).exp();
                    let k = scale / EXP_DENOM;
                    let base_val = offset + scale * (1.0 - 1.0 / EXP_DENOM);
                    for dst in out {
                        *dst = base_val + k * e;
                        e *= step_mul;
                    }
                    return;
                }
                if self.decay > 0.0
                    && self.decay_curve == Curve::Exp
                    && t0 >= ah
                    && t_last < ahd
                    && t_last < gate
                {
                    let inv_d = 1.0 / self.decay;
                    let mut e = (-5.0 * (t0 - ah) * inv_d).exp();
                    let step_mul = (-5.0 * inv_sr * inv_d).exp();
                    let span = scale * (1.0 - sustain);
                    let k = span / EXP_DENOM;
                    let base_val = offset + scale * sustain + span * (1.0 - 1.0 / EXP_DENOM);
                    for dst in out {
                        *dst = base_val + k * e;
                        e *= step_mul;
                    }
                    return;
                }
                if release > 0.0
                    && release_curve == Curve::Exp
                    && t0 >= gate
                    && t_last < gate + release
                {
                    let start = self.before_release(gate, sustain);
                    let inv_r = 1.0 / release;
                    let mut e = (-5.0 * (t0 - gate) * inv_r).exp();
                    let step_mul = (-5.0 * inv_sr * inv_r).exp();
                    let span = scale * start;
                    let k = span / EXP_DENOM;
                    let base_val = offset + span * (1.0 - 1.0 / EXP_DENOM);
                    for dst in out {
                        *dst = base_val + k * e;
                        e *= step_mul;
                    }
                    return;
                }
            }
        }

        for (i, dst) in out.iter_mut().enumerate() {
            let elapsed = (base_sample + i) as f64 * inv_sr;
            *dst = offset + scale * self.value(elapsed, gate);
        }
    }

    /// The active duration from voice onset for a voice `gate`.
    pub fn duration(&self, gate: f64) -> f64 {
        match self.mode {
            EnvelopeMode::Gated { release, .. } => gate + release,
            EnvelopeMode::OneShot => self.attack + self.hold + self.decay,
        }
    }
}

/// The direction of a slide application.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlideDir {
    /// `~s<target`: reaches the target exactly at the tied note's onset.
    Arriving,
    /// `~s>target`: leaves the target at the tied note's onset.
    Departing,
}

/// A parsed slide recipe: an absolute duration and a curve.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SlideRecipe {
    pub duration: f64,
    pub curve: Curve,
}

/// A parsed `ramp` signal: a curved interpolation from `from` to `to` over
/// `dur` seconds, then held at `to`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RampRecipe {
    pub dur: f64,
    pub curve: Curve,
    pub from: f64,
    pub to: f64,
    pub sync: LfoSync,
}

impl RampRecipe {
    /// The ramp value at time `t` seconds.
    pub fn value(&self, t: f64) -> f64 {
        if t <= 0.0 {
            return self.from;
        }
        if self.dur <= 0.0 || self.dur.is_nan() || t >= self.dur {
            return self.to;
        }
        self.from + (self.to - self.from) * self.curve.eval(t / self.dur)
    }
}

/// The minimum pulse width accepted by the shared pulse/square shape.
pub(crate) const PULSE_PW_MIN: f64 = 0.01;
/// The maximum pulse width accepted by the shared pulse/square shape.
pub(crate) const PULSE_PW_MAX: f64 = 0.99;

/// Clamp a pulse width into the shared `0.01..=0.99` range.
#[inline]
pub(crate) fn clamp_pw(pw: f64) -> f64 {
    pw.clamp(PULSE_PW_MIN, PULSE_PW_MAX)
}

/// Ideal bipolar sine at normalized phase `p`.
#[inline]
pub(crate) fn ideal_sine(p: f64) -> f64 {
    (std::f64::consts::TAU * p).sin()
}

/// Ideal bipolar saw at normalized phase `p`.
#[inline]
pub(crate) fn ideal_saw(p: f64) -> f64 {
    2.0 * p - 1.0
}

/// Ideal bipolar pulse at normalized phase `p` and clamped width `pw`.
#[inline]
pub(crate) fn ideal_pulse(p: f64, pw: f64) -> f64 {
    if p < clamp_pw(pw) {
        1.0
    } else {
        -1.0
    }
}

/// The shared ideal (non-band-limited) periodic waveform set: `sine`, `tri`,
/// `saw`, and `pulse` (with `square` as a pulse alias).
///
/// Every shape outputs a bipolar value in `[-1.0, 1.0]` and uses the same phase
/// convention: phase `0.0` is the start of the cycle and the waveform is
/// sampled before any advancement. `osc bandlimit=none` and the stateless
/// `lfo` recipes both evaluate through these functions, so their shared shapes
/// agree sample-for-sample when evaluated at matching phase values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LfoShape {
    Sine,
    Tri,
    Saw,
    Pulse,
    /// Piecewise-constant uniform noise, one value per integer cycle.
    RandStep,
    /// Cosine-interpolated noise between consecutive integer cycles.
    RandSmooth,
}

impl LfoShape {
    /// Parse a shape name. `square` is an alias of `pulse`.
    pub fn parse(name: &str, line: usize) -> Result<LfoShape> {
        match name {
            "sine" => Ok(LfoShape::Sine),
            "tri" => Ok(LfoShape::Tri),
            "saw" => Ok(LfoShape::Saw),
            "pulse" | "square" => Ok(LfoShape::Pulse),
            "rand.step" => Ok(LfoShape::RandStep),
            "rand.smooth" => Ok(LfoShape::RandSmooth),
            _ => Err(Error::at(line, format!("unknown lfo shape '{}'", name))),
        }
    }

    /// Evaluate the bipolar waveform at `total_cycles` for `seed`.
    ///
    /// `pw` is the pulse width, ignored for every non-pulse shape. Shared by
    /// the stateless [`LfoRecipe`] and the stateful `dsp::lfo::Lfo` block word
    /// so both use identical formulas.
    pub fn value(self, seed: i64, total_cycles: f64, pw: f64) -> f64 {
        match self {
            LfoShape::Sine => ideal_sine(crate::util::wrap_unit(total_cycles)),
            LfoShape::Tri => tri(crate::util::wrap_unit(total_cycles)),
            LfoShape::Saw => ideal_saw(crate::util::wrap_unit(total_cycles)),
            LfoShape::Pulse => ideal_pulse(crate::util::wrap_unit(total_cycles), pw),
            LfoShape::RandStep => crate::util::hash_unit_bipolar(seed, total_cycles.floor() as i64),
            LfoShape::RandSmooth => {
                let cycle = total_cycles.floor();
                let frac = total_cycles - cycle;
                let a = crate::util::hash_unit_bipolar(seed, cycle as i64);
                let b = crate::util::hash_unit_bipolar(seed, cycle as i64 + 1);
                interpolate_noise(a, b, frac)
            }
        }
    }
}

#[inline]
fn interpolate_noise(a: f64, b: f64, frac: f64) -> f64 {
    let blend = 0.5 - 0.5 * (std::f64::consts::PI * frac).cos();
    a + (b - a) * blend
}

/// How an LFO advances its cycle count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LfoSync {
    /// Reset to the voice onset: `total_cycles = phase + elapsed * freq`.
    Key,
    /// Free-running on score time: `total_cycles = phase + score_time * freq`.
    Free,
    /// Reset at the start of each pattern: `total_cycles = phase + pattern_time * freq`.
    Pattern,
}

impl LfoSync {
    /// Parse a sync mode.
    pub fn parse(name: &str, line: usize) -> Result<LfoSync> {
        match name {
            "key" => Ok(LfoSync::Key),
            "free" => Ok(LfoSync::Free),
            "pattern" => Ok(LfoSync::Pattern),
            _ => Err(Error::at(line, format!("unknown lfo sync '{}'", name))),
        }
    }
}

/// A parsed LFO recipe: a stateless function of a cycle count.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LfoRecipe {
    pub shape: LfoShape,
    /// Cycle frequency in Hz (cycles per second).
    pub freq: f64,
    /// Phase offset in cycles, wrapped into `[0.0, 1.0)`.
    pub phase: f64,
    pub sync: LfoSync,
    pub seed: i64,
    /// Static pulse width for `pulse`/`square`, clamped at evaluation time.
    /// Ignored for every other shape.
    pub pw: f64,
}

impl LfoRecipe {
    /// Evaluate the waveform at `total_cycles` (phase offset already included).
    #[inline]
    pub fn value(&self, total_cycles: f64) -> f64 {
        self.shape.value(self.seed, total_cycles, self.pw)
    }

    /// Evaluate `offset + scale * self.value(phase + (base_idx + i) * step)`
    /// over a uniform block, using a phasor recurrence for `LfoShape::Sine`.
    #[inline]
    pub fn eval_affine_block(
        &self,
        out: &mut [f64],
        base_idx: usize,
        step: f64,
        offset: f64,
        scale: f64,
    ) {
        if self.shape == LfoShape::Sine {
            let p0 = crate::util::wrap_unit(self.phase + base_idx as f64 * step);
            let (mut s, mut c) = (std::f64::consts::TAU * p0).sin_cos();
            let (sd, cd) = (std::f64::consts::TAU * step).sin_cos();
            for dst in out {
                *dst = offset + scale * s;
                let ns = s * cd + c * sd;
                c = c * cd - s * sd;
                s = ns;
            }
            return;
        }
        self.eval_block(out, |i| (base_idx + i) as f64 * step, offset, scale);
    }

    /// Sample a monotonically advancing LFO. Most blocks of a random LFO
    /// stay within one cycle, so both noise endpoints can be shared.
    pub(crate) fn eval_block(
        &self,
        out: &mut [f64],
        advance: impl Fn(usize) -> f64,
        offset: f64,
        scale: f64,
    ) {
        if !out.is_empty() && matches!(self.shape, LfoShape::RandStep | LfoShape::RandSmooth) {
            let cycle = (self.phase + advance(0)).floor();
            if cycle == (self.phase + advance(out.len() - 1)).floor() {
                let a = crate::util::hash_unit_bipolar(self.seed, cycle as i64);
                if self.shape == LfoShape::RandStep {
                    out.fill(offset + scale * a);
                    return;
                }
                let b = crate::util::hash_unit_bipolar(self.seed, cycle as i64 + 1);
                for (i, dst) in out.iter_mut().enumerate() {
                    let frac = self.phase + advance(i) - cycle;
                    *dst = offset + scale * interpolate_noise(a, b, frac);
                }
                return;
            }
        }
        for (i, dst) in out.iter_mut().enumerate() {
            let cycles = self.phase + advance(i);
            *dst = offset + scale * self.value(cycles);
        }
    }
}

/// Ideal bipolar triangle over one normalized cycle.
#[inline]
pub(crate) fn ideal_tri(p: f64) -> f64 {
    tri(p)
}

/// Bipolar triangle over one normalized cycle.
fn tri(p: f64) -> f64 {
    if p < 0.25 {
        4.0 * p
    } else if p < 0.75 {
        2.0 - 4.0 * p
    } else {
        4.0 * p - 4.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approx(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-9, "{a} != {b}");
    }

    #[test]
    fn curves_hit_exact_endpoints() {
        for curve in [Curve::Lin, Curve::Exp, Curve::In, Curve::S] {
            approx(curve.eval(0.0), 0.0);
            approx(curve.eval(1.0), 1.0);
            assert!(curve.eval(0.5) > 0.0 && curve.eval(0.5) < 1.0);
        }
        approx(Curve::Lin.eval(0.25), 0.25);
        approx(Curve::S.eval(0.5), 0.5);
    }

    #[test]
    fn exp_is_ease_out() {
        // Ease-out rises faster than linear near the start.
        assert!(Curve::Exp.eval(0.25) > Curve::Lin.eval(0.25));
    }

    #[test]
    fn in_is_ease_in_and_mirrors_exp() {
        // Ease-in rises slower than linear near the start.
        assert!(Curve::In.eval(0.25) < Curve::Lin.eval(0.25));
        // Exact mirror relationship: In(t) + Exp(1 - t) == 1.
        for step in 0..=100 {
            let t = step as f64 / 100.0;
            approx(Curve::In.eval(t) + Curve::Exp.eval(1.0 - t), 1.0);
        }
    }

    #[test]
    fn s_is_smooth_symmetric_and_monotone() {
        // Symmetric around the midpoint: S(t) + S(1 - t) == 1.
        for step in 0..=100 {
            let t = step as f64 / 100.0;
            approx(Curve::S.eval(t) + Curve::S.eval(1.0 - t), 1.0);
        }
        // Slow at the edges, faster in the middle than a linear ramp.
        assert!(Curve::S.eval(0.25) < 0.25);
        assert!(Curve::S.eval(0.5) > Curve::S.eval(0.25));
        // Strictly monotone increasing.
        let mut previous = Curve::S.eval(0.0);
        for step in 1..=100 {
            let value = Curve::S.eval(step as f64 / 100.0);
            assert!(value > previous, "{value} !> {previous}");
            previous = value;
        }
    }

    #[test]
    fn unknown_curve_is_rejected() {
        assert!(Curve::parse("lin", 1).is_ok());
        assert!(Curve::parse("exp", 1).is_ok());
        assert!(Curve::parse("in", 1).is_ok());
        assert!(Curve::parse("s", 1).is_ok());
        let err = Curve::parse("bounce", 3).unwrap_err();
        assert_eq!(err.line, Some(3));
    }

    fn one_shot(attack: f64, hold: f64, decay: f64) -> EnvelopeRecipe {
        EnvelopeRecipe {
            attack,
            attack_curve: Curve::Lin,
            hold,
            decay,
            decay_curve: Curve::Lin,
            mode: EnvelopeMode::OneShot,
        }
    }

    fn gated(attack: f64, hold: f64, decay: f64, sustain: f64, release: f64) -> EnvelopeRecipe {
        EnvelopeRecipe {
            attack,
            attack_curve: Curve::Lin,
            hold,
            decay,
            decay_curve: Curve::Lin,
            mode: EnvelopeMode::Gated {
                sustain,
                release,
                release_curve: Curve::Lin,
            },
        }
    }

    #[test]
    fn envelope_segments_and_endpoints() {
        let env = gated(1.0, 0.0, 1.0, 0.5, 1.0);
        // Attack endpoint.
        approx(env.value(0.0, 10.0), 0.0);
        approx(env.value(1.0, 10.0), 1.0);
        // Decay midpoint.
        approx(env.value(1.5, 10.0), 0.75);
        // Sustain.
        approx(env.value(5.0, 10.0), 0.5);
        // Release from sustain.
        approx(env.value(10.0, 10.0), 0.5);
        approx(env.value(10.5, 10.0), 0.25);
        approx(env.value(11.0, 10.0), 0.0);
        approx(env.value(12.0, 10.0), 0.0);
    }

    #[test]
    fn release_starts_from_the_current_value() {
        let env = gated(1.0, 0.0, 1.0, 0.5, 1.0);
        // Gate closes mid-attack at 0.5, where the value is 0.5.
        approx(env.value(0.5, 0.5), 0.5);
        approx(env.value(1.0, 0.5), 0.25);
        approx(env.value(1.5, 0.5), 0.0);
    }

    fn lfo(shape: LfoShape) -> LfoRecipe {
        LfoRecipe {
            shape,
            freq: 1.0,
            phase: 0.0,
            sync: LfoSync::Key,
            seed: 5,
            pw: 0.5,
        }
    }

    #[test]
    fn lfo_shapes_hit_their_key_points() {
        approx(lfo(LfoShape::Sine).value(0.0), 0.0);
        approx(lfo(LfoShape::Sine).value(0.25), 1.0);
        approx(lfo(LfoShape::Sine).value(0.75), -1.0);

        approx(lfo(LfoShape::Tri).value(0.0), 0.0);
        approx(lfo(LfoShape::Tri).value(0.25), 1.0);
        approx(lfo(LfoShape::Tri).value(0.5), 0.0);
        approx(lfo(LfoShape::Tri).value(0.75), -1.0);

        approx(lfo(LfoShape::Saw).value(0.0), -1.0);
        approx(lfo(LfoShape::Saw).value(0.25), -0.5);
        approx(lfo(LfoShape::Saw).value(0.5), 0.0);

        approx(lfo(LfoShape::Pulse).value(0.49), 1.0);
        approx(lfo(LfoShape::Pulse).value(0.5), -1.0);

        // `pulse` honors a static width and clamps it to `0.01..=0.99`.
        let mut quarter = lfo(LfoShape::Pulse);
        quarter.pw = 0.25;
        approx(quarter.value(0.24), 1.0);
        approx(quarter.value(0.25), -1.0);
        let mut narrow = lfo(LfoShape::Pulse);
        narrow.pw = 0.0;
        approx(narrow.value(0.01), -1.0);
        approx(narrow.value(0.009), 1.0);
    }

    #[test]
    fn lfo_noise_is_deterministic_and_smooth_is_interpolated() {
        let step = lfo(LfoShape::RandStep);
        // Constant over a cycle, and equal to the raw hash.
        approx(step.value(3.2), crate::util::hash_unit_bipolar(5, 3));
        approx(step.value(3.9), step.value(3.0));
        assert_ne!(step.value(3.0), step.value(4.0));

        let smooth = lfo(LfoShape::RandSmooth);
        // At integer cycles the interpolation matches the step values...
        approx(smooth.value(3.0), crate::util::hash_unit_bipolar(5, 3));
        // ...and it lies between neighbors mid-cycle.
        let mid = smooth.value(3.5);
        let lo = crate::util::hash_unit_bipolar(5, 3).min(crate::util::hash_unit_bipolar(5, 4));
        let hi = crate::util::hash_unit_bipolar(5, 3).max(crate::util::hash_unit_bipolar(5, 4));
        assert!(mid >= lo && mid <= hi);
    }

    #[test]
    fn lfo_shapes_stay_bipolar_and_parse() {
        for shape in [
            LfoShape::Sine,
            LfoShape::Tri,
            LfoShape::Saw,
            LfoShape::Pulse,
            LfoShape::RandStep,
            LfoShape::RandSmooth,
        ] {
            let recipe = lfo(shape);
            for step in 0..200 {
                let value = recipe.value(step as f64 / 7.0);
                assert!((-1.0..=1.0).contains(&value), "{shape:?}: {value}");
            }
        }
        assert_eq!(
            LfoShape::parse("rand.smooth", 1).unwrap(),
            LfoShape::RandSmooth
        );
        assert_eq!(LfoShape::parse("rand.step", 1).unwrap(), LfoShape::RandStep);
        // `pulse` is the canonical name and `square` is an accepted alias.
        assert_eq!(LfoShape::parse("pulse", 1).unwrap(), LfoShape::Pulse);
        assert_eq!(LfoShape::parse("square", 1).unwrap(), LfoShape::Pulse);
        assert!(LfoShape::parse("wibble", 2).unwrap_err().line == Some(2));
        assert_eq!(LfoSync::parse("free", 1).unwrap(), LfoSync::Free);
        assert_eq!(LfoSync::parse("pattern", 1).unwrap(), LfoSync::Pattern);
        assert!(LfoSync::parse("loose", 1).is_err());
    }

    #[test]
    fn ramp_interpolates_and_holds_endpoints() {
        let ramp = RampRecipe {
            dur: 2.0,
            curve: Curve::Lin,
            from: 1.0,
            to: 3.0,
            sync: LfoSync::Pattern,
        };
        // Before and at the temporal start the ramp holds `from`.
        approx(ramp.value(-1.0), 1.0);
        approx(ramp.value(0.0), 1.0);
        approx(ramp.value(1.0), 2.0);
        // At and after `dur` it holds `to`.
        approx(ramp.value(2.0), 3.0);
        approx(ramp.value(10.0), 3.0);

        // Curves reach the exact endpoints too.
        for curve in [Curve::Lin, Curve::Exp, Curve::In, Curve::S] {
            let ramp = RampRecipe {
                dur: 1.0,
                curve,
                from: 0.0,
                to: 1.0,
                sync: LfoSync::Key,
            };
            approx(ramp.value(0.0), 0.0);
            approx(ramp.value(1.0), 1.0);
            assert!(ramp.value(0.5).is_finite());
        }
        // A zero duration holds `to` immediately.
        let instant = RampRecipe {
            dur: 0.0,
            curve: Curve::Lin,
            from: 5.0,
            to: 7.0,
            sync: LfoSync::Pattern,
        };
        approx(instant.value(0.0), 5.0);
        approx(instant.value(1e-9), 7.0);
    }

    #[test]
    fn zero_length_segments_do_not_divide_by_zero() {
        let env = gated(0.0, 0.0, 0.0, 0.8, 0.0);
        approx(env.value(0.0, 1.0), 0.8);
        approx(env.value(0.5, 1.0), 0.8);
        approx(env.value(1.5, 1.0), 0.0);
        // Every combination of zero-length segments stays finite.
        for shape in [
            one_shot(0.0, 0.0, 0.0),
            one_shot(0.0, 0.0, 0.5),
            one_shot(0.2, 0.0, 0.0),
            gated(0.0, 0.0, 0.0, 0.5, 0.0),
            gated(0.0, 0.0, 0.0, 1.0, 0.5),
        ] {
            for t in [-0.5, 0.0, 0.25, 1.0, 10.0] {
                for gate in [0.0, 0.5, 10.0] {
                    let value = shape.value(t, gate);
                    assert!(value.is_finite(), "{value} at t={t} gate={gate}");
                }
            }
        }
    }

    #[test]
    fn one_shot_envelopes_run_their_segments_and_ignore_the_gate() {
        // D.
        let d = one_shot(0.0, 0.0, 0.5);
        approx(d.value(0.0, 100.0), 1.0);
        approx(d.value(0.25, 100.0), 0.5);
        approx(d.value(0.5, 100.0), 0.0);
        approx(d.value(0.6, 100.0), 0.0);
        // AD.
        let ad = one_shot(0.25, 0.0, 0.25);
        approx(ad.value(0.0, 100.0), 0.0);
        approx(ad.value(0.25, 100.0), 1.0);
        approx(ad.value(0.375, 100.0), 0.5);
        approx(ad.value(0.5, 100.0), 0.0);
        // HD.
        let hd = one_shot(0.0, 0.2, 0.1);
        approx(hd.value(0.1, 100.0), 1.0);
        approx(hd.value(0.2, 100.0), 1.0);
        approx(hd.value(0.25, 100.0), 0.5);
        approx(hd.value(0.3, 100.0), 0.0);
        // AHD.
        let ahd = one_shot(0.1, 0.1, 0.1);
        approx(ahd.value(0.05, 100.0), 0.5);
        approx(ahd.value(0.2, 100.0), 1.0);
        approx(ahd.value(0.25, 100.0), 0.5);
        approx(ahd.value(0.3, 100.0), 0.0);
        // The gate is ignored: values do not change with `gate`.
        for gate in [0.0, 0.15, 100.0] {
            approx(ahd.value(0.15, gate), 1.0);
            approx(ahd.value(0.25, gate), 0.5);
        }
        // Degenerate zero-length decays fall straight to zero.
        approx(one_shot(0.0, 0.0, 0.0).value(0.0, 1.0), 0.0);
        approx(one_shot(0.0, 0.2, 0.0).value(0.1, 1.0), 1.0);
        approx(one_shot(0.0, 0.2, 0.0).value(0.2, 1.0), 0.0);
    }

    #[test]
    fn one_shot_envelopes_follow_their_curves() {
        let lin_attack = one_shot(1.0, 0.0, 0.0);
        let exp_attack = EnvelopeRecipe {
            attack: 1.0,
            attack_curve: Curve::Exp,
            hold: 0.0,
            decay: 0.0,
            decay_curve: Curve::Lin,
            mode: EnvelopeMode::OneShot,
        };
        approx(lin_attack.value(0.25, 10.0), 0.25);
        approx(exp_attack.value(0.25, 10.0), Curve::Exp.eval(0.25));
        assert!(exp_attack.value(0.25, 10.0) > lin_attack.value(0.25, 10.0));

        let lin_decay = one_shot(0.0, 0.0, 1.0);
        let exp_decay = EnvelopeRecipe {
            attack: 0.0,
            attack_curve: Curve::Lin,
            hold: 0.0,
            decay: 1.0,
            decay_curve: Curve::Exp,
            mode: EnvelopeMode::OneShot,
        };
        approx(lin_decay.value(0.25, 10.0), 0.75);
        approx(exp_decay.value(0.25, 10.0), 1.0 - Curve::Exp.eval(0.25));
        assert!(exp_decay.value(0.25, 10.0) < lin_decay.value(0.25, 10.0));
    }

    #[test]
    fn gated_envelopes_hit_their_segments() {
        // ADS with sustain and no release: holds sustain then drops at the gate.
        let ads = gated(0.2, 0.0, 0.2, 0.5, 0.0);
        approx(ads.value(0.1, 1.0), 0.5);
        approx(ads.value(0.2, 1.0), 1.0);
        approx(ads.value(0.4, 1.0), 0.5);
        approx(ads.value(0.9, 1.0), 0.5);
        approx(ads.value(1.0, 1.0), 0.0);
        // AHDSR hits every segment, including a flat hold.
        let ahdsr = gated(0.1, 0.1, 0.1, 0.5, 0.2);
        approx(ahdsr.value(0.15, 1.0), 1.0);
        approx(ahdsr.value(0.2, 1.0), 1.0);
        approx(ahdsr.value(0.25, 1.0), 0.75);
        approx(ahdsr.value(0.3, 1.0), 0.5);
        approx(ahdsr.value(0.5, 1.0), 0.5);
        approx(ahdsr.value(1.0, 1.0), 0.5);
        approx(ahdsr.value(1.1, 1.0), 0.25);
        approx(ahdsr.value(1.2, 1.0), 0.0);
    }

    #[test]
    fn earlier_gate_releases_from_the_current_value() {
        // Mid-attack: gate at 0.5 where the value is 0.5.
        let mid_attack = gated(1.0, 0.0, 1.0, 0.5, 1.0);
        approx(mid_attack.value(0.5, 0.5), 0.5);
        approx(mid_attack.value(1.0, 0.5), 0.25);
        // During hold: releases from 1.0.
        let mid_hold = gated(0.1, 0.5, 1.0, 0.5, 1.0);
        approx(mid_hold.value(0.3, 0.3), 1.0);
        approx(mid_hold.value(0.8, 0.3), 0.5);
        // During decay: releases from the mid-decay value.
        let mid_decay = gated(0.0, 0.0, 1.0, 0.0, 1.0);
        approx(mid_decay.value(0.5, 0.5), 0.5);
        approx(mid_decay.value(1.0, 0.5), 0.25);
    }

    #[test]
    fn gated_attack_release_shapes_hold_until_the_gate() {
        // R: no attack, sustain 1.0, no decay.
        let r = gated(0.0, 0.0, 0.0, 1.0, 0.5);
        approx(r.value(0.0, 1.0), 1.0);
        approx(r.value(0.9, 1.0), 1.0);
        approx(r.value(1.0, 1.0), 1.0);
        approx(r.value(1.25, 1.0), 0.5);
        approx(r.value(1.5, 1.0), 0.0);
        // A zero gate releases from 1.0 immediately.
        approx(r.value(0.25, 0.0), 0.5);
        // AR: rises during attack, holds until the gate.
        let ar = gated(0.25, 0.0, 0.0, 1.0, 0.5);
        approx(ar.value(0.0, 1.0), 0.0);
        approx(ar.value(0.25, 1.0), 1.0);
        approx(ar.value(1.0, 1.0), 1.0);
        approx(ar.value(1.25, 1.0), 0.5);
        // Early gate-off mid-attack.
        approx(ar.value(0.125, 0.125), 0.5);
        approx(ar.value(0.375, 0.125), 0.25);
        // A zero gate on an AR never rises.
        approx(ar.value(0.0, 0.0), 0.0);
        approx(ar.value(0.1, 0.0), 0.0);
    }

    #[test]
    fn negative_time_is_silent() {
        approx(one_shot(0.5, 0.5, 0.5).value(-1.0, 10.0), 0.0);
        approx(gated(0.5, 0.5, 0.5, 0.5, 1.0).value(-1.0, 10.0), 0.0);
    }

    #[test]
    fn eval_affine_block_matches_scalar_evaluation() {
        let envs = [
            EnvelopeRecipe {
                attack: 0.01,
                attack_curve: Curve::Lin,
                hold: 0.0,
                decay: 0.2,
                decay_curve: Curve::Exp,
                mode: EnvelopeMode::OneShot,
            },
            EnvelopeRecipe {
                attack: 0.5,
                attack_curve: Curve::In,
                hold: 0.0,
                decay: 0.4,
                decay_curve: Curve::Exp,
                mode: EnvelopeMode::Gated {
                    sustain: 0.35,
                    release: 0.6,
                    release_curve: Curve::Exp,
                },
            },
        ];
        let inv_sr = 1.0 / 1000.0;
        let mut block = [0.0; 64];
        for env in envs {
            for start in (0..2200).step_by(64) {
                env.eval_affine_block(&mut block, start, inv_sr, 1.3, 12.5, 3.2);
                for (i, &got) in block.iter().enumerate() {
                    let expected = 12.5 + 3.2 * env.value((start + i) as f64 * inv_sr, 1.3);
                    assert!(
                        (got - expected).abs() < 1e-12,
                        "start={start} i={i}: {got} vs {expected}"
                    );
                }
            }
        }

        let sine_lfo = LfoRecipe {
            shape: LfoShape::Sine,
            freq: 2.4,
            phase: 0.17,
            sync: LfoSync::Free,
            seed: 0,
            pw: 0.5,
        };
        let step = 2.4 / 48000.0;
        for start in [0usize, 64, 10_000, 1_000_000] {
            sine_lfo.eval_affine_block(&mut block, start, step, 1830.0, 1150.0);
            for (i, &got) in block.iter().enumerate() {
                let expected = 1830.0 + 1150.0 * sine_lfo.value(0.17 + (start + i) as f64 * step);
                assert!(
                    (got - expected).abs() < 1e-10,
                    "lfo start={start} i={i}: {got} vs {expected}"
                );
            }
        }
    }

    #[test]
    fn random_lfo_blocks_match_scalar_within_and_across_cycles() {
        for shape in [LfoShape::RandStep, LfoShape::RandSmooth] {
            let lfo = LfoRecipe {
                shape,
                freq: 8.0,
                phase: 0.125,
                sync: LfoSync::Free,
                seed: -31,
                pw: 0.5,
            };
            let step = lfo.freq / 1024.0;
            let mut out = [0.0; 64];
            for start in [0, 49, 112, 220] {
                lfo.eval_affine_block(&mut out, start, step, 0.25, -0.75);
                for (i, &v) in out.iter().enumerate() {
                    let phase = lfo.phase + (start + i) as f64 * step;
                    assert_eq!(v, 0.25 - 0.75 * lfo.value(phase));
                }
            }
        }
    }

    #[test]
    fn envelope_duration_reports_active_time() {
        approx(one_shot(0.1, 0.2, 0.3).duration(10.0), 0.6);
        approx(gated(0.1, 0.2, 0.3, 0.5, 0.4).duration(2.0), 2.4);
        approx(gated(0.0, 0.0, 0.0, 1.0, 0.5).duration(0.0), 0.5);
    }
}
