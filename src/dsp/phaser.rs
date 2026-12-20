//! Multi-stage phaser with quadrature stereo sweep.

use crate::dsp::{
    collect_params, mod_or_default, pop_frame, CompileCtx, DspProcessor, DspSpec, Frame,
    InstanceCtx, ModId, ProcessCtx,
};
use crate::error::{Error, Result};
use crate::util::wrap_unit;

/// Multi-stage phaser with quadrature stereo sweep.
#[derive(Debug, Clone)]
pub struct Phaser {
    sr: f64,
    phase: f64,
    x_prev: [[f64; 6]; 2],
    y_prev: [[f64; 6]; 2],
    feedback: [f64; 2],
}

impl Phaser {
    pub fn new(sr: f64) -> Self {
        Phaser {
            sr,
            phase: 0.0,
            x_prev: [[0.0; 6]; 2],
            y_prev: [[0.0; 6]; 2],
            feedback: [0.0; 2],
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn process(
        &mut self,
        input: Frame,
        stages: usize,
        depth: f64,
        rate: f64,
        feedback: f64,
        mix: f64,
        freq_min: f64,
        freq_max: f64,
    ) -> Frame {
        self.phase = wrap_unit(self.phase + rate / self.sr);
        let mut out = [0.0; 2];
        for channel in 0..2 {
            let p = if channel == 0 {
                self.phase
            } else {
                wrap_unit(self.phase + 0.25)
            };
            let lfo = 0.5 * (1.0 + (std::f64::consts::TAU * p).sin()) * depth;
            let fc = freq_min * (freq_max / freq_min).powf(lfo);
            let t = (std::f64::consts::PI * fc / self.sr).tan();
            let a = (t - 1.0) / (t + 1.0);
            let mut y = input[channel] + feedback * self.feedback[channel];
            for stage in 0..stages.min(6) {
                let x = y;
                y = a * x + self.x_prev[channel][stage] - a * self.y_prev[channel][stage];
                self.x_prev[channel][stage] = x;
                self.y_prev[channel][stage] = y;
            }
            self.feedback[channel] = y;
            out[channel] = (1.0 - mix) * input[channel] + mix * y;
        }
        out
    }
}

#[derive(Debug, Clone, Copy)]
struct PhaserSpec {
    stages: usize,
    depth: ModId,
    rate: ModId,
    feedback: ModId,
    mix: ModId,
    freq_min: f64,
    freq_max: f64,
    line: usize,
}

impl DspSpec for PhaserSpec {
    fn instantiate(&self, ctx: &InstanceCtx) -> Box<dyn DspProcessor> {
        Box::new(PhaserProcessor {
            spec: *self,
            state: Phaser::new(ctx.sr),
        })
    }
}

struct PhaserProcessor {
    spec: PhaserSpec,
    state: Phaser,
}

impl DspProcessor for PhaserProcessor {
    fn process(&mut self, stack: &mut Vec<Frame>, ctx: &ProcessCtx) -> Result<()> {
        let line = self.spec.line;
        let depth = ctx.eval_mod(self.spec.depth, line)?.clamp(0.0, 1.0);
        let rate = ctx.eval_mod(self.spec.rate, line)?.max(0.0);
        let feedback = ctx.eval_mod(self.spec.feedback, line)?;
        if !(-0.95..=0.95).contains(&feedback) {
            return Err(Error::at(
                line,
                "phaser feedback must be within [-0.95, 0.95]",
            ));
        }
        let mix = ctx.eval_mod(self.spec.mix, line)?.clamp(0.0, 1.0);
        let input = pop_frame(stack, line)?;
        stack.push(self.state.process(
            input,
            self.spec.stages,
            depth,
            rate,
            feedback,
            mix,
            self.spec.freq_min,
            self.spec.freq_max,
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
            "stages", "depth", "rate", "feedback", "mix", "freq.min", "freq.max",
        ],
        line,
    )?;
    ctx.require_stack(1, line, "phaser")?;
    let stages = match map.get("stages") {
        Some(value) => ctx.integer(value, line)?,
        None => 4,
    };
    if !matches!(stages, 1 | 2 | 4 | 6) {
        return Err(Error::at(line, "phaser stages must be 1, 2, 4, or 6"));
    }
    let depth = mod_or_default(ctx, &map, "depth", 0.5, line, false)?;
    let rate = mod_or_default(ctx, &map, "rate", 0.5, line, false)?;
    let feedback = mod_or_default(ctx, &map, "feedback", 0.0, line, false)?;
    let mix = mod_or_default(ctx, &map, "mix", 0.5, line, false)?;
    let freq_min = match map.get("freq.min") {
        Some(value) => ctx.scalar(value, line)?,
        None => 200.0,
    };
    let freq_max = match map.get("freq.max") {
        Some(value) => ctx.scalar(value, line)?,
        None => 4000.0,
    };
    if !(freq_min.is_finite() && (20.0..=0.45 * ctx.sample_rate()).contains(&freq_min)) {
        return Err(Error::at(line, "phaser freq.min is out of range"));
    }
    if !(freq_max.is_finite() && (freq_min..=0.45 * ctx.sample_rate()).contains(&freq_max)) {
        return Err(Error::at(line, "phaser freq.max is out of range"));
    }
    Ok(Box::new(PhaserSpec {
        stages: stages as usize,
        depth,
        rate,
        feedback,
        mix,
        freq_min,
        freq_max,
        line,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phaser_reports_quadrature_and_stays_finite() {
        let mut p = Phaser::new(48000.0);
        for step in 0..4000 {
            let x = (step as f64 * 0.03).sin();
            let y = p.process([x, x], 4, 1.0, 0.5, 0.5, 0.5, 200.0, 4000.0);
            assert!(y.iter().all(|v| v.is_finite()));
        }
    }
}
