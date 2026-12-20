//! Time-varying signals: curves, envelopes, and slides.
//!
//! A signal is a recipe that produces a value as a function of time. The first
//! version exposes two constructors, `adsr` and `slide`, both built on a small
//! extensible [`Curve`] type. Signal recipes are parsed once per command
//! preparation with the current dynamic scope resolved, then instantiated
//! independently for each voice so voices never share envelope or slide state.

use crate::error::{Error, Result};

/// A normalized interpolation curve over `t` in `[0, 1]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Curve {
    /// Linear interpolation: `p(t) = t`.
    Lin,
    /// Endpoint-safe ease-out with a fixed shape parameter `k = 5`.
    Exp,
}

impl Curve {
    /// Parse a curve modifier name.
    pub fn parse(name: &str, line: usize) -> Result<Curve> {
        match name {
            "lin" => Ok(Curve::Lin),
            "exp" => Ok(Curve::Exp),
            _ => Err(Error::at(line, format!("unknown curve '{}'", name))),
        }
    }

    /// Evaluate the curve at `t`, clamped to `[0, 1]`.
    ///
    /// `Exp` is `(1 - e^(-5t)) / (1 - e^(-5))`, which reaches exact endpoints
    /// including zero and needs no nonzero endpoint.
    pub fn eval(self, t: f64) -> f64 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Curve::Lin => t,
            Curve::Exp => (1.0 - (-5.0f64 * t).exp()) / (1.0 - (-5.0f64).exp()),
        }
    }
}

/// A parsed ADSR envelope recipe.
///
/// Segment durations are absolute seconds; `sustain` is a finite level. The
/// shape is `0 -> 1` during attack, `1 -> sustain` during decay, sustain until
/// the gate closes, and `sustain -> 0` during release.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EnvelopeRecipe {
    pub attack: f64,
    pub attack_curve: Curve,
    pub decay: f64,
    pub decay_curve: Curve,
    pub sustain: f64,
    pub release: f64,
    pub release_curve: Curve,
}

impl EnvelopeRecipe {
    /// Envelope value `t` seconds after the voice onset, releasing at `gate`.
    ///
    /// When the gate closes during attack or decay, release begins immediately
    /// from the current value rather than waiting for those phases.
    pub fn value(&self, t: f64, gate: f64) -> f64 {
        if t < gate {
            return self.before_release(t);
        }
        let start = self.before_release(gate);
        if self.release <= 0.0 {
            return 0.0;
        }
        let progress = (t - gate) / self.release;
        if progress >= 1.0 {
            return 0.0;
        }
        start + (0.0 - start) * self.release_curve.eval(progress)
    }

    /// The pre-release value at `t` seconds after onset.
    fn before_release(&self, t: f64) -> f64 {
        if t < self.attack {
            return self.attack_curve.eval(t / self.attack);
        }
        let after_attack = t - self.attack;
        if after_attack < self.decay {
            let progress = if self.decay <= 0.0 {
                1.0
            } else {
                self.decay_curve.eval(after_attack / self.decay)
            };
            return 1.0 + (self.sustain - 1.0) * progress;
        }
        self.sustain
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

/// An LFO waveform. Every shape outputs a bipolar value in `[-1.0, 1.0]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LfoShape {
    Sine,
    Tri,
    Saw,
    Square,
    /// Piecewise-constant uniform noise, one value per integer cycle.
    RandStep,
    /// Cosine-interpolated noise between consecutive integer cycles.
    RandSmooth,
}

impl LfoShape {
    /// Parse a shape name.
    pub fn parse(name: &str, line: usize) -> Result<LfoShape> {
        match name {
            "sine" => Ok(LfoShape::Sine),
            "tri" => Ok(LfoShape::Tri),
            "saw" => Ok(LfoShape::Saw),
            "square" => Ok(LfoShape::Square),
            "rand.step" => Ok(LfoShape::RandStep),
            "rand.smooth" => Ok(LfoShape::RandSmooth),
            _ => Err(Error::at(line, format!("unknown lfo shape '{}'", name))),
        }
    }
}

/// How an LFO advances its cycle count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LfoSync {
    /// Reset to the voice onset: `total_cycles = phase + elapsed * freq`.
    Key,
    /// Free-running on score time: `total_cycles = phase + score_time * freq`.
    Free,
}

impl LfoSync {
    /// Parse a sync mode.
    pub fn parse(name: &str, line: usize) -> Result<LfoSync> {
        match name {
            "key" => Ok(LfoSync::Key),
            "free" => Ok(LfoSync::Free),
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
}

impl LfoRecipe {
    /// Evaluate the waveform at `total_cycles` (phase offset already included).
    pub fn value(&self, total_cycles: f64) -> f64 {
        match self.shape {
            LfoShape::Sine => (std::f64::consts::TAU * total_cycles.rem_euclid(1.0)).sin(),
            LfoShape::Tri => tri(total_cycles.rem_euclid(1.0)),
            LfoShape::Saw => 2.0 * total_cycles.rem_euclid(1.0) - 1.0,
            LfoShape::Square => {
                if total_cycles.rem_euclid(1.0) < 0.5 {
                    1.0
                } else {
                    -1.0
                }
            }
            LfoShape::RandStep => {
                crate::util::hash_unit_bipolar(self.seed, total_cycles.floor() as i64)
            }
            LfoShape::RandSmooth => {
                let cycle = total_cycles.floor();
                let frac = total_cycles - cycle;
                let a = crate::util::hash_unit_bipolar(self.seed, cycle as i64);
                let b = crate::util::hash_unit_bipolar(self.seed, cycle as i64 + 1);
                let blend = 0.5 - 0.5 * (std::f64::consts::PI * frac).cos();
                a + (b - a) * blend
            }
        }
    }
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
        for curve in [Curve::Lin, Curve::Exp] {
            approx(curve.eval(0.0), 0.0);
            approx(curve.eval(1.0), 1.0);
            assert!(curve.eval(0.5) > 0.0 && curve.eval(0.5) < 1.0);
        }
        approx(Curve::Lin.eval(0.25), 0.25);
    }

    #[test]
    fn exp_is_ease_out() {
        // Ease-out rises faster than linear near the start.
        assert!(Curve::Exp.eval(0.25) > Curve::Lin.eval(0.25));
    }

    #[test]
    fn unknown_curve_is_rejected() {
        assert!(Curve::parse("lin", 1).is_ok());
        assert!(Curve::parse("exp", 1).is_ok());
        let err = Curve::parse("bounce", 3).unwrap_err();
        assert_eq!(err.line, Some(3));
    }

    #[test]
    fn envelope_segments_and_endpoints() {
        let env = EnvelopeRecipe {
            attack: 1.0,
            attack_curve: Curve::Lin,
            decay: 1.0,
            decay_curve: Curve::Lin,
            sustain: 0.5,
            release: 1.0,
            release_curve: Curve::Lin,
        };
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
        let env = EnvelopeRecipe {
            attack: 1.0,
            attack_curve: Curve::Lin,
            decay: 1.0,
            decay_curve: Curve::Lin,
            sustain: 0.5,
            release: 1.0,
            release_curve: Curve::Lin,
        };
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

        approx(lfo(LfoShape::Square).value(0.49), 1.0);
        approx(lfo(LfoShape::Square).value(0.5), -1.0);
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
            LfoShape::Square,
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
        assert!(LfoShape::parse("wibble", 2).unwrap_err().line == Some(2));
        assert_eq!(LfoSync::parse("free", 1).unwrap(), LfoSync::Free);
        assert!(LfoSync::parse("loose", 1).is_err());
    }

    #[test]
    fn zero_length_segments_do_not_divide_by_zero() {
        let env = EnvelopeRecipe {
            attack: 0.0,
            attack_curve: Curve::Lin,
            decay: 0.0,
            decay_curve: Curve::Lin,
            sustain: 0.8,
            release: 0.0,
            release_curve: Curve::Lin,
        };
        approx(env.value(0.0, 1.0), 0.8);
        approx(env.value(0.5, 1.0), 0.8);
        approx(env.value(1.5, 1.0), 0.0);
    }
}
