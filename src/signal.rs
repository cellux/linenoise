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
