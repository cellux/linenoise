//! Modular CV / signal-conditioning algorithms: stateful `lfo`, `slew`,
//! `sh` (sample-and-hold), and `follow` (envelope follower).
//!
//! Like the rest of `dsp`, these types know nothing about the score language:
//! each is a small state machine whose `process` methods take already-evaluated
//! scalar parameters per sample. Stereo frames are `[f64; 2]`.

use crate::dsp::Frame;
use crate::signal::LfoShape;

/// One-pole smoothing coefficient for a time constant `d` seconds at `sr`.
///
/// `coeff(d) = if d == 0.0 { 0.0 } else { exp(-1 / (d * sr)) }`, matching the
/// compressor's attack/release coefficient. A zero time constant makes the
/// filter an exact identity.
pub fn coeff(d: f64, sr: f64) -> f64 {
    if d == 0.0 {
        0.0
    } else {
        (-1.0 / (d * sr)).exp()
    }
}

/// A stateful low-frequency oscillator whose `rate` (Hz) is modulated per
/// sample.
///
/// `cycles` starts at `initial_phase` so sample 0 reads the exact initial
/// phase; each `process` call returns the waveform value at the current cycle
/// count and then advances by `rate.max(0.0) / sr`.
#[derive(Debug, Clone)]
pub struct Lfo {
    shape: LfoShape,
    sr: f64,
    seed: i64,
    cycles: f64,
}

impl Lfo {
    pub fn new(shape: LfoShape, sr: f64, seed: i64, initial_phase: f64) -> Self {
        Lfo {
            shape,
            sr,
            seed,
            cycles: initial_phase,
        }
    }

    pub fn process(&mut self, rate: f64) -> f64 {
        let value = self.shape.value(self.seed, self.cycles);
        self.cycles += rate.max(0.0) / self.sr;
        value
    }
}

/// Asymmetric slew limiter / lag processor.
///
/// Rise and fall coefficients are precomputed from scalar durations. With both
/// durations zero the processor is an exact identity.
#[derive(Debug, Clone)]
pub struct Slew {
    rise_coeff: f64,
    fall_coeff: f64,
    y: [f64; 2],
}

impl Slew {
    pub fn new(rise: f64, fall: f64, sr: f64) -> Self {
        Slew {
            rise_coeff: coeff(rise, sr),
            fall_coeff: coeff(fall, sr),
            y: [0.0; 2],
        }
    }

    pub fn process(&mut self, input: Frame) -> Frame {
        for (channel, sample) in input.iter().enumerate() {
            let c = if *sample > self.y[channel] {
                self.rise_coeff
            } else {
                self.fall_coeff
            };
            self.y[channel] = c * self.y[channel] + (1.0 - c) * sample;
        }
        self.y
    }
}

/// Triggered sample-and-hold.
///
/// `input` is held; a rising edge of the mono downmix of `trig` across
/// `threshold` latches a new value. `prev_trig` starts at `0.0`, so a trigger
/// that begins above threshold latches on sample 0.
#[derive(Debug, Clone)]
pub struct Sh {
    held: [f64; 2],
    prev_trig: f64,
}

impl Default for Sh {
    fn default() -> Self {
        Sh::new()
    }
}

impl Sh {
    pub fn new() -> Self {
        Sh {
            held: [0.0; 2],
            prev_trig: 0.0,
        }
    }

    pub fn process(&mut self, input: Frame, trig: Frame, threshold: f64) -> Frame {
        let t = 0.5 * (trig[0] + trig[1]);
        if self.prev_trig <= threshold && t > threshold {
            self.held = input;
        }
        self.prev_trig = t;
        self.held
    }
}

/// Stereo-linked peak envelope follower.
#[derive(Debug, Clone)]
pub struct Follow {
    attack_coeff: f64,
    release_coeff: f64,
    env: f64,
}

impl Follow {
    pub fn new(attack: f64, release: f64, sr: f64) -> Self {
        Follow {
            attack_coeff: coeff(attack, sr),
            release_coeff: coeff(release, sr),
            env: 0.0,
        }
    }

    pub fn process(&mut self, input: Frame) -> Frame {
        let peak = input[0].abs().max(input[1].abs());
        let c = if peak > self.env {
            self.attack_coeff
        } else {
            self.release_coeff
        };
        self.env = c * self.env + (1.0 - c) * peak;
        [self.env, self.env]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slew_zero_is_identity() {
        let mut slew = Slew::new(0.0, 0.0, 48000.0);
        for input in [[0.3, -0.7], [1.0, 0.0], [-0.2, 0.9]] {
            assert_eq!(slew.process(input), input);
        }
    }

    #[test]
    fn slew_rises_and_falls_asymmetrically() {
        let mut slew = Slew::new(0.01, 0.05, 48000.0);
        // A step from 0 to 1 rises faster than it would fall back to 0.
        let mut rise = 0.0;
        for _ in 0..240 {
            rise = slew.process([1.0, 1.0])[0];
        }
        let mut fall = rise;
        for _ in 0..240 {
            fall = slew.process([0.0, 0.0])[0];
        }
        assert!(rise > 0.0 && rise < 1.0);
        assert!(fall > 0.0 && fall < rise);
        assert!((rise - (1.0 - coeff(0.01, 48000.0).powi(240))).abs() < 1e-9);
    }

    #[test]
    fn sh_latches_on_sample_zero_and_rising_edges_only() {
        let mut sh = Sh::new();
        // Trigger starts above threshold: sample 0 latches immediately.
        let held = sh.process([0.5, 0.5], [1.0, 1.0], 0.0);
        assert_eq!(held, [0.5, 0.5]);
        // While the trigger stays high the input is ignored.
        let held = sh.process([0.9, 0.9], [1.0, 1.0], 0.0);
        assert_eq!(held, [0.5, 0.5]);
        // Falling then staying low does not re-latch.
        sh.process([0.9, 0.9], [-1.0, -1.0], 0.0);
        let held = sh.process([0.9, 0.9], [-1.0, -1.0], 0.0);
        assert_eq!(held, [0.5, 0.5]);
        // A new rising edge latches the current input.
        let held = sh.process([0.25, -0.25], [1.0, 1.0], 0.0);
        assert_eq!(held, [0.25, -0.25]);
    }

    #[test]
    fn follow_tracks_peak_and_stays_non_negative() {
        let mut follow = Follow::new(0.001, 0.05, 48000.0);
        let mut env = 0.0;
        for _ in 0..480 {
            env = follow.process([0.8, -0.6])[0];
        }
        assert!(env > 0.0 && env <= 0.8001);
        // Release is slower than attack: the envelope decays gradually.
        let peak = env;
        let mut decayed = env;
        for _ in 0..48 {
            decayed = follow.process([0.0, 0.0])[0];
            assert!(decayed >= 0.0);
        }
        assert!(decayed > 0.0 && decayed < peak);
    }

    #[test]
    fn lfo_starts_at_initial_phase_and_advances() {
        let mut lfo = Lfo::new(LfoShape::Sine, 48000.0, 0, 0.25);
        // sin(2*pi*0.25) = 1.0.
        assert!((lfo.process(1.0) - 1.0).abs() < 1e-12);
        // One full cycle later (48000 more samples) it returns to the start.
        let mut value = 0.0;
        for _ in 0..48000 {
            value = lfo.process(1.0);
        }
        assert!((value - 1.0).abs() < 1e-9);
    }

    #[test]
    fn lfo_rate_is_clamped_non_negative() {
        let mut lfo = Lfo::new(LfoShape::Saw, 48000.0, 0, 0.0);
        // A negative rate holds the cycle count (and so the value).
        let first = lfo.process(-5.0);
        let second = lfo.process(-5.0);
        assert_eq!(first, second);
    }
}
