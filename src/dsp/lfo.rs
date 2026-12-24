//! Stateful low-frequency oscillator whose rate and pulse width can be
//! modulated per sample.

use crate::dsp::{
    collect_params, mod_or_default, CompileCtx, DspProcessor, DspSpec, EnvEffect, Frame,
    InstanceCtx, ModId, ProcessCtx,
};
use crate::error::{Error, Result};
use crate::signal::LfoShape;
use crate::util::{hash_unit, wrap_unit};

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

    /// Evaluate the waveform at the current cycle count and advance by
    /// `rate.max(0.0) / sr`. `pw` is the pulse width, ignored for non-pulse
    /// shapes and clamped by the shared shape evaluator.
    pub fn process(&mut self, rate: f64, pw: f64) -> f64 {
        let value = self.shape.value(self.seed, self.cycles, pw);
        self.cycles += rate.max(0.0) / self.sr;
        value
    }
}

#[derive(Debug, Clone, Copy)]
struct LfoSpec {
    shape: LfoShape,
    rate: ModId,
    pw: ModId,
    phase: f64,
    free: bool,
    seed: i64,
    node_index: u64,
    line: usize,
}

impl DspSpec for LfoSpec {
    fn stack_effect(&self) -> (i64, i64) {
        (0, 1)
    }

    fn env_effect(&self) -> EnvEffect {
        EnvEffect::PushEmpty
    }

    fn instantiate(&self, ctx: &InstanceCtx) -> Box<dyn DspProcessor> {
        let initial = if self.free {
            hash_unit(
                self.seed,
                ctx.voice_index,
                ctx.unison_index,
                self.node_index,
            )
        } else {
            self.phase
        };
        Box::new(LfoProcessor {
            spec: *self,
            state: Lfo::new(self.shape, ctx.sr, self.seed, initial),
        })
    }
}

struct LfoProcessor {
    spec: LfoSpec,
    state: Lfo,
}

impl DspProcessor for LfoProcessor {
    fn process(&mut self, stack: &mut Vec<Frame>, ctx: &ProcessCtx) -> Result<()> {
        let rate = ctx.eval_mod(self.spec.rate, self.spec.line)?;
        let pw = ctx.eval_mod(self.spec.pw, self.spec.line)?;
        let value = self.state.process(rate, pw);
        stack.push([value, value]);
        Ok(())
    }
}

pub fn compile(
    params: &[(String, String)],
    line: usize,
    ctx: &mut dyn CompileCtx,
) -> Result<Box<dyn DspSpec>> {
    let map = collect_params(params, &["shape", "rate", "pw", "phase", "seed"], line)?;
    let shape = match map.get("shape") {
        Some(value) => {
            let expanded = ctx.expand_plain(value, line)?;
            LfoShape::parse(&expanded, line)?
        }
        None => LfoShape::Sine,
    };
    let rate = mod_or_default(ctx, &map, "rate", 1.0, line, false)?;
    let pw = mod_or_default(ctx, &map, "pw", 0.5, line, false)?;
    let (phase, free) = match map.get("phase") {
        Some(value) => {
            let expanded = ctx.expand_plain(value, line)?;
            if expanded == "free" {
                (0.0, true)
            } else {
                let value = ctx.parse_scalar(&expanded, line)?;
                if !value.is_finite() {
                    return Err(Error::at(line, "lfo phase must be a finite number"));
                }
                (wrap_unit(value), false)
            }
        }
        None => (0.0, false),
    };
    let seed = match map.get("seed") {
        Some(value) => ctx.integer(value, line)?,
        None => 0,
    };
    let node_index = ctx.node_index();
    Ok(Box::new(LfoSpec {
        shape,
        rate,
        pw,
        phase,
        free,
        seed,
        node_index,
        line,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lfo_starts_at_initial_phase_and_advances() {
        let mut lfo = Lfo::new(LfoShape::Sine, 48000.0, 0, 0.25);
        assert!((lfo.process(1.0, 0.5) - 1.0).abs() < 1e-12);
        let mut value = 0.0;
        for _ in 0..48000 {
            value = lfo.process(1.0, 0.5);
        }
        assert!((value - 1.0).abs() < 1e-9);
    }

    #[test]
    fn lfo_rate_is_clamped_non_negative() {
        let mut lfo = Lfo::new(LfoShape::Saw, 48000.0, 0, 0.0);
        let first = lfo.process(-5.0, 0.5);
        let second = lfo.process(-5.0, 0.5);
        assert_eq!(first, second);
    }

    #[test]
    fn lfo_pulse_honors_width_and_clamps() {
        let mut lfo = Lfo::new(LfoShape::Pulse, 1000.0, 0, 0.0);
        // Width 0.25: high for the first quarter cycle, low afterwards.
        assert_eq!(lfo.process(0.0, 0.25), 1.0);
        // Advance to phase 0.25 (skip ahead quickly).
        lfo = Lfo::new(LfoShape::Pulse, 1000.0, 0, 0.25);
        assert_eq!(lfo.process(0.0, 0.25), -1.0);
        // Width is clamped into `0.01..=0.99`.
        let mut narrow = Lfo::new(LfoShape::Pulse, 1000.0, 0, 0.0);
        assert_eq!(narrow.process(0.0, -3.0), 1.0);
        let mut wide = Lfo::new(LfoShape::Pulse, 1000.0, 0, 0.5);
        assert_eq!(wide.process(0.0, 2.0), 1.0);
    }
}
