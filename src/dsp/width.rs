//! Mid/side stereo width control with optional bass mono-ing.

use crate::dsp::{
    collect_params, mod_or_default, pop_frame, CompileCtx, DspProcessor, DspSpec, Frame,
    InstanceCtx, ModId, ProcessCtx,
};
use crate::error::{Error, Result};

/// Stereo width and bass-mono processor.
#[derive(Debug, Clone)]
pub struct Width {
    alpha: f64,
    lp: [f64; 2],
    active: bool,
}

impl Width {
    pub fn new(sr: f64, bass_mono: f64) -> Self {
        let active = bass_mono > 0.0;
        let fc = bass_mono.min(0.45 * sr);
        let alpha = 1.0 - (-std::f64::consts::TAU * fc / sr).exp();
        Width {
            alpha,
            lp: [0.0; 2],
            active,
        }
    }

    pub fn process(&mut self, input: Frame, amount: f64) -> Frame {
        let amount = amount.clamp(0.0, 2.0);
        if !self.active {
            let m = 0.5 * (input[0] + input[1]);
            let s = 0.5 * (input[0] - input[1]) * amount;
            return [m + s, m - s];
        }
        let mut lo = [0.0; 2];
        let mut hi = [0.0; 2];
        for channel in 0..2 {
            self.lp[channel] += self.alpha * (input[channel] - self.lp[channel]);
            lo[channel] = self.lp[channel];
            hi[channel] = input[channel] - self.lp[channel];
        }
        let lo_m = 0.5 * (lo[0] + lo[1]);
        let hi_m = 0.5 * (hi[0] + hi[1]);
        let hi_s = 0.5 * (hi[0] - hi[1]) * amount;
        [lo_m + hi_m + hi_s, lo_m + hi_m - hi_s]
    }
}

#[derive(Debug, Clone, Copy)]
struct WidthSpec {
    amount: ModId,
    bass_mono: f64,
    line: usize,
}

impl DspSpec for WidthSpec {
    fn instantiate(&self, ctx: &InstanceCtx) -> Box<dyn DspProcessor> {
        Box::new(WidthProcessor {
            spec: *self,
            state: Width::new(ctx.sr, self.bass_mono),
        })
    }
}

struct WidthProcessor {
    spec: WidthSpec,
    state: Width,
}

impl DspProcessor for WidthProcessor {
    fn process(&mut self, stack: &mut Vec<Frame>, ctx: &ProcessCtx) -> Result<()> {
        let line = self.spec.line;
        let amount = ctx.eval_mod(self.spec.amount, line)?;
        let input = pop_frame(stack, line)?;
        stack.push(self.state.process(input, amount));
        Ok(())
    }
}

pub fn compile(
    params: &[(String, String)],
    line: usize,
    ctx: &mut dyn CompileCtx,
) -> Result<Box<dyn DspSpec>> {
    let map = collect_params(params, &["amount", "bass.mono"], line)?;
    ctx.require_stack(1, line, "width")?;
    let amount = mod_or_default(ctx, &map, "amount", 1.0, line, false)?;
    let bass_mono = match map.get("bass.mono") {
        Some(value) => ctx.scalar(value, line)?,
        None => 0.0,
    };
    if !(bass_mono.is_finite() && (0.0..=500.0).contains(&bass_mono)) {
        return Err(Error::at(
            line,
            "width bass.mono must be within [0, 500] Hz",
        ));
    }
    Ok(Box::new(WidthSpec {
        amount,
        bass_mono,
        line,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn width_amount_controls_the_side_signal() {
        let input = [0.75, 0.25];
        let mut mono = Width::new(48000.0, 0.0);
        let m = mono.process(input, 0.0);
        assert!((m[0] - 0.5).abs() < 1e-12 && (m[1] - 0.5).abs() < 1e-12);

        let mut unity = Width::new(48000.0, 0.0);
        assert_eq!(unity.process(input, 1.0), input);

        let mut wide = Width::new(48000.0, 0.0);
        let w = wide.process(input, 2.0);
        assert!((w[0] - 1.0).abs() < 1e-12 && w[1].abs() < 1e-12);
    }

    #[test]
    fn bass_mono_sums_low_frequencies() {
        let sr = 48000.0;
        let mut width = Width::new(sr, 200.0);
        // A steady low-frequency stereo difference should collapse to mono.
        for _ in 0..48000 {
            let _ = width.process([0.5, -0.5], 1.0);
        }
        let out = width.process([0.5, -0.5], 1.0);
        assert!((out[0] - out[1]).abs() < 1e-3, "low band not mono: {out:?}");
    }
}
