//! Stereo-linked peak compressor with optional external sidechain.

use crate::dsp::{
    collect_params, mod_or_default, pop_frame, smoothing_coeff, CompileCtx, DspProcessor, DspSpec,
    Frame, InstanceCtx, ModId, ProcessCtx,
};
use crate::error::{Error, Result};

/// Stereo-linked peak compressor.
#[derive(Debug, Clone)]
pub struct Compress {
    env: f64,
}

impl Default for Compress {
    fn default() -> Self {
        Compress::new()
    }
}

impl Compress {
    pub fn new() -> Self {
        Compress { env: 1.0 }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn process(
        &mut self,
        input: Frame,
        threshold_db: f64,
        ratio: f64,
        attack_coeff: f64,
        release_coeff: f64,
        level: f64,
        sidechain: Option<f64>,
    ) -> Frame {
        // Without a sidechain the detector reads the input peak; with one it
        // reads the mono downmix of the sidechain signal (clamped away from
        // zero so `log10` stays finite).
        let peak = match sidechain {
            Some(value) => value.abs().max(1e-12),
            None => input[0].abs().max(input[1].abs()).max(1e-12),
        };
        let over = 20.0 * peak.log10() - threshold_db;
        let target = if over > 0.0 && ratio > 1.0 {
            10f64.powf(-over * (1.0 - 1.0 / ratio) / 20.0)
        } else {
            1.0
        };
        let coeff = if target < self.env {
            attack_coeff
        } else {
            release_coeff
        };
        self.env = coeff * self.env + (1.0 - coeff) * target;
        [input[0] * self.env * level, input[1] * self.env * level]
    }
}

#[derive(Debug, Clone, Copy)]
struct CompressSpec {
    threshold: ModId,
    ratio: ModId,
    attack_coeff: f64,
    release_coeff: f64,
    level: ModId,
    sidechain: Option<ModId>,
    line: usize,
}

impl DspSpec for CompressSpec {
    fn instantiate(&self, _ctx: &InstanceCtx) -> Box<dyn DspProcessor> {
        Box::new(CompressProcessor {
            spec: *self,
            state: Compress::new(),
        })
    }
}

struct CompressProcessor {
    spec: CompressSpec,
    state: Compress,
}

impl DspProcessor for CompressProcessor {
    fn process(&mut self, stack: &mut Vec<Frame>, ctx: &ProcessCtx) -> Result<()> {
        let line = self.spec.line;
        let threshold = ctx.eval_mod(self.spec.threshold, line)?.min(0.0);
        let ratio = ctx.eval_mod(self.spec.ratio, line)?.max(1.0);
        let level = ctx.eval_mod(self.spec.level, line)?.max(0.0);
        let sidechain = match self.spec.sidechain {
            Some(id) => Some(ctx.eval_mod(id, line)?),
            None => None,
        };
        let input = pop_frame(stack, line)?;
        stack.push(self.state.process(
            input,
            threshold,
            ratio,
            self.spec.attack_coeff,
            self.spec.release_coeff,
            level,
            sidechain,
        ));
        Ok(())
    }
}

pub fn compile(
    params: &[(String, String)],
    line: usize,
    ctx: &mut dyn CompileCtx,
) -> Result<Box<dyn DspSpec>> {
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
    ctx.require_stack(1, line, "compress")?;
    let threshold = mod_or_default(ctx, &map, "threshold", -12.0, line, false)?;
    let ratio = mod_or_default(ctx, &map, "ratio", 4.0, line, false)?;
    let attack = match map.get("attack") {
        Some(value) => ctx.duration(value, line)?,
        None => 0.01,
    };
    let release = match map.get("release") {
        Some(value) => ctx.duration(value, line)?,
        None => 0.1,
    };
    if attack < 0.0 || release < 0.0 {
        return Err(Error::at(
            line,
            "compressor attack and release must be non-negative",
        ));
    }
    let sr = ctx.sample_rate();
    let attack_coeff = smoothing_coeff(attack, sr);
    let release_coeff = smoothing_coeff(release, sr);
    let level = mod_or_default(ctx, &map, "level", 1.0, line, false)?;
    let sidechain = match map.get("sidechain") {
        Some(value) => Some(ctx.mod_signal(value, line, false)?),
        None => None,
    };
    Ok(Box::new(CompressSpec {
        threshold,
        ratio,
        attack_coeff,
        release_coeff,
        level,
        sidechain,
        line,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compressor_reduces_loud_signals() {
        let mut c = Compress::new();
        let attack = smoothing_coeff(0.001, 48000.0);
        for _ in 0..2000 {
            let _ = c.process([1.0, 1.0], -20.0, 8.0, attack, attack, 1.0, None);
        }
        let y = c.process([1.0, 1.0], -20.0, 8.0, attack, attack, 1.0, None);
        assert!(y[0] < 0.5, "compressor did not reduce: {}", y[0]);
    }
}
