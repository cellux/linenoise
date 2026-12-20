//! West-coast style continuous wavefolder.

use crate::dsp::{
    collect_params, mod_or_default, pop_frame, CompileCtx, DspProcessor, DspSpec, Frame,
    InstanceCtx, ModId, ProcessCtx,
};
use crate::error::Result;
use crate::util::wrap_unit;

/// A continuous triangle wavefolder with a symmetry-driven DC blocker.
#[derive(Debug, Clone)]
pub struct Fold {
    r: f64,
    dc_in: [f64; 2],
    dc_out: [f64; 2],
}

impl Fold {
    pub fn new(sr: f64) -> Self {
        Fold {
            r: (1.0 - std::f64::consts::TAU * 20.0 / sr).clamp(0.0, 0.9999),
            dc_in: [0.0; 2],
            dc_out: [0.0; 2],
        }
    }

    pub fn process(&mut self, input: Frame, drive: f64, symmetry: f64, mix: f64) -> Frame {
        let drive = drive.max(0.0);
        let symmetry = symmetry.clamp(-1.0, 1.0);
        let mix = mix.clamp(0.0, 1.0);
        let blend = (symmetry.abs() * 20.0).min(1.0);
        let mut out = [0.0; 2];
        for channel in 0..2 {
            let u = input[channel] * drive + 0.5 * symmetry;
            let t = wrap_unit((u + 1.0) * 0.25) * 4.0;
            let y = if t < 2.0 { t - 1.0 } else { 3.0 - t };
            let dc = y - self.dc_in[channel] + self.r * self.dc_out[channel];
            self.dc_in[channel] = y;
            self.dc_out[channel] = dc;
            let wet = y + blend * (dc - y);
            out[channel] = (1.0 - mix) * input[channel] + mix * wet;
        }
        out
    }
}

#[derive(Debug, Clone, Copy)]
struct FoldSpec {
    drive: ModId,
    symmetry: ModId,
    mix: ModId,
    line: usize,
}

impl DspSpec for FoldSpec {
    fn instantiate(&self, ctx: &InstanceCtx) -> Box<dyn DspProcessor> {
        Box::new(FoldProcessor {
            spec: *self,
            state: Fold::new(ctx.sr),
        })
    }
}

struct FoldProcessor {
    spec: FoldSpec,
    state: Fold,
}

impl DspProcessor for FoldProcessor {
    fn process(&mut self, stack: &mut Vec<Frame>, ctx: &ProcessCtx) -> Result<()> {
        let line = self.spec.line;
        let drive = ctx.eval_mod(self.spec.drive, line)?;
        let symmetry = ctx.eval_mod(self.spec.symmetry, line)?;
        let mix = ctx.eval_mod(self.spec.mix, line)?;
        let input = pop_frame(stack, line)?;
        stack.push(self.state.process(input, drive, symmetry, mix));
        Ok(())
    }
}

pub fn compile(
    params: &[(String, String)],
    line: usize,
    ctx: &mut dyn CompileCtx,
) -> Result<Box<dyn DspSpec>> {
    let map = collect_params(params, &["drive", "symmetry", "mix"], line)?;
    ctx.require_stack(1, line, "fold")?;
    let drive = mod_or_default(ctx, &map, "drive", 1.0, line, false)?;
    let symmetry = mod_or_default(ctx, &map, "symmetry", 0.0, line, false)?;
    let mix = mod_or_default(ctx, &map, "mix", 1.0, line, false)?;
    Ok(Box::new(FoldSpec {
        drive,
        symmetry,
        mix,
        line,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unity_drive_is_exact_identity() {
        let mut fold = Fold::new(48000.0);
        for step in 0..2000 {
            let x = (step as f64 * 0.01).sin(); // in [-1, 1]
            let y = fold.process([x, x], 1.0, 0.0, 1.0);
            assert!((y[0] - x).abs() < 1e-9, "step {step}: {} vs {x}", y[0]);
        }
    }

    #[test]
    fn folding_stays_bounded_and_symmetry_is_dc_free() {
        let mut fold = Fold::new(48000.0);
        let mut sum = 0.0;
        for step in 0..48000 {
            let x = (std::f64::consts::TAU * step as f64 * 220.0 / 48000.0).sin();
            let y = fold.process([x, x], 4.0, 0.5, 1.0);
            // The symmetry-driven DC blocker can overshoot the folder's own
            // [-1, 1] range slightly; it only needs to stay finite and bounded.
            assert!(y[0].is_finite() && y[0].abs() <= 2.0);
            sum += y[0];
        }
        assert!((sum / 48000.0).abs() < 5e-2, "dc offset: {}", sum / 48000.0);
    }

    #[test]
    fn folder_output_stays_within_unity() {
        let mut fold = Fold::new(48000.0);
        for step in 0..48000 {
            let x = 2.0 * (std::f64::consts::TAU * step as f64 * 220.0 / 48000.0).sin();
            let y = fold.process([x, x], 4.0, 0.0, 1.0);
            assert!(y[0].is_finite() && y[0].abs() <= 1.0 + 1e-9);
        }
    }
}
