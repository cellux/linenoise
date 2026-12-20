//! Attack/sustain transient shaper.

use crate::dsp::{
    collect_params, db_to_lin, mod_or_default, pop_frame, smoothing_coeff, CompileCtx,
    DspProcessor, DspSpec, Frame, InstanceCtx, ModId, ProcessCtx,
};
use crate::error::{Error, Result};

/// Peak-follower state.
#[derive(Debug, Clone, Copy)]
struct Follower {
    attack: f64,
    release: f64,
    value: f64,
}

impl Follower {
    #[inline]
    fn step(&mut self, input: f64) -> f64 {
        let coeff = if input > self.value {
            self.attack
        } else {
            self.release
        };
        self.value = coeff * self.value + (1.0 - coeff) * input;
        self.value
    }
}

/// Stereo-linked transient shaper.
#[derive(Debug, Clone)]
pub struct Transient {
    fast: Follower,
    med: Follower,
    slow: Follower,
}

impl Transient {
    pub fn new(sr: f64, speed: f64) -> Self {
        let speed = speed.clamp(0.25, 4.0);
        let make = |attack: f64, release: f64| Follower {
            attack: smoothing_coeff(attack / speed, sr),
            release: smoothing_coeff(release / speed, sr),
            value: 0.0,
        };
        Transient {
            fast: make(0.0005, 0.015),
            med: make(0.012, 0.030),
            slow: make(0.015, 0.250),
        }
    }

    pub fn process(&mut self, input: Frame, attack: f64, sustain: f64) -> Frame {
        let attack = attack.clamp(-1.0, 1.0);
        let sustain = sustain.clamp(-1.0, 1.0);
        let peak = input[0].abs().max(input[1].abs());
        let fast = self.fast.step(peak);
        let med = self.med.step(peak);
        let slow = self.slow.step(peak);
        if attack == 0.0 && sustain == 0.0 {
            return input;
        }
        let atk_env = ((fast - med).max(0.0) / fast.max(1e-6)).clamp(0.0, 1.0);
        let sus_env = ((slow - fast).max(0.0) / slow.max(1e-6)).clamp(0.0, 1.0);
        let gain = db_to_lin(attack * 12.0 * atk_env + sustain * 12.0 * sus_env);
        [input[0] * gain, input[1] * gain]
    }
}

#[derive(Debug, Clone, Copy)]
struct TransientSpec {
    attack: ModId,
    sustain: ModId,
    speed: f64,
    line: usize,
}

impl DspSpec for TransientSpec {
    fn instantiate(&self, ctx: &InstanceCtx) -> Box<dyn DspProcessor> {
        Box::new(TransientProcessor {
            spec: *self,
            state: Transient::new(ctx.sr, self.speed),
        })
    }
}

struct TransientProcessor {
    spec: TransientSpec,
    state: Transient,
}

impl DspProcessor for TransientProcessor {
    fn process(&mut self, stack: &mut Vec<Frame>, ctx: &ProcessCtx) -> Result<()> {
        let line = self.spec.line;
        let attack = ctx.eval_mod(self.spec.attack, line)?;
        let sustain = ctx.eval_mod(self.spec.sustain, line)?;
        let input = pop_frame(stack, line)?;
        stack.push(self.state.process(input, attack, sustain));
        Ok(())
    }
}

pub fn compile(
    params: &[(String, String)],
    line: usize,
    ctx: &mut dyn CompileCtx,
) -> Result<Box<dyn DspSpec>> {
    let map = collect_params(params, &["attack", "sustain", "speed"], line)?;
    ctx.require_stack(1, line, "transient")?;
    let attack = mod_or_default(ctx, &map, "attack", 0.0, line, false)?;
    let sustain = mod_or_default(ctx, &map, "sustain", 0.0, line, false)?;
    let speed = match map.get("speed") {
        Some(value) => ctx.scalar(value, line)?,
        None => 1.0,
    };
    if !(speed.is_finite() && (0.25..=4.0).contains(&speed)) {
        return Err(Error::at(line, "transient speed must be within [0.25, 4]"));
    }
    Ok(Box::new(TransientSpec {
        attack,
        sustain,
        speed,
        line,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_controls_is_exact_identity() {
        let mut shaper = Transient::new(48000.0, 1.0);
        for step in 0..100 {
            let x = (step as f64 * 0.01).sin();
            assert_eq!(shaper.process([x, -x], 0.0, 0.0), [x, -x]);
        }
    }

    #[test]
    fn positive_attack_boosts_the_onset_peak() {
        let sr = 48000.0;
        let mut plain = Transient::new(sr, 1.0);
        let mut shaped = Transient::new(sr, 1.0);
        let mut plain_peak: f64 = 0.0;
        let mut shaped_peak: f64 = 0.0;
        for step in 0..4800 {
            // Short percussive burst then silence.
            let x = if step < 48 { 1.0 } else { 0.0 };
            plain_peak = plain_peak.max(plain.process([x, x], 0.0, 0.0)[0].abs());
            shaped_peak = shaped_peak.max(shaped.process([x, x], 1.0, 0.0)[0].abs());
        }
        assert!(
            shaped_peak > plain_peak + 0.05,
            "onset not boosted: {shaped_peak} vs {plain_peak}"
        );
    }

    #[test]
    fn negative_sustain_reduces_tail_level() {
        let sr = 48000.0;
        let mut plain = Transient::new(sr, 1.0);
        let mut tight = Transient::new(sr, 1.0);
        let mut plain_tail = 0.0;
        let mut tight_tail = 0.0;
        for step in 0..4800 {
            // Short loud hit followed by a quieter sustain body so `slow` sits
            // well above `fast` throughout the tail.
            let x = if step < 480 { 1.0 } else { 0.25 };
            let a = plain.process([x, x], 0.0, 0.0)[0];
            let b = tight.process([x, x], 0.0, -1.0)[0];
            if step > 1000 {
                plain_tail += a * a;
                tight_tail += b * b;
            }
        }
        assert!(
            tight_tail < plain_tail * 0.5,
            "negative sustain did not reduce tail: {tight_tail} vs {plain_tail}"
        );
    }
}
