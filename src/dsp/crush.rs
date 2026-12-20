//! Bit crusher and sample-rate decimator.

use crate::dsp::{
    collect_params, mod_or_default, pop_frame, CompileCtx, DspProcessor, DspSpec, Frame,
    InstanceCtx, ModId, ProcessCtx,
};
use crate::error::Result;

/// Bit crusher / decimator.
#[derive(Debug, Clone)]
pub struct Crush {
    sr: f64,
    phase: f64,
    hold: [f64; 2],
}

impl Crush {
    pub fn new(sr: f64) -> Self {
        Crush {
            sr,
            phase: 1.0,
            hold: [0.0; 2],
        }
    }

    pub fn process(&mut self, input: Frame, rate: f64, bits: f64, mix: f64) -> Frame {
        self.phase += rate / self.sr;
        if self.phase >= 1.0 {
            self.phase -= 1.0;
            let steps = 2f64.powf(bits - 1.0);
            self.hold = [
                (input[0] * steps).round() / steps,
                (input[1] * steps).round() / steps,
            ];
        }
        [
            (1.0 - mix) * input[0] + mix * self.hold[0],
            (1.0 - mix) * input[1] + mix * self.hold[1],
        ]
    }
}

#[derive(Debug, Clone, Copy)]
struct CrushSpec {
    rate: ModId,
    bits: ModId,
    mix: ModId,
    line: usize,
}

impl DspSpec for CrushSpec {
    fn instantiate(&self, ctx: &InstanceCtx) -> Box<dyn DspProcessor> {
        Box::new(CrushProcessor {
            spec: *self,
            state: Crush::new(ctx.sr),
        })
    }
}

struct CrushProcessor {
    spec: CrushSpec,
    state: Crush,
}

impl DspProcessor for CrushProcessor {
    fn process(&mut self, stack: &mut Vec<Frame>, ctx: &ProcessCtx) -> Result<()> {
        let line = self.spec.line;
        let rate = ctx
            .eval_mod(self.spec.rate, line)?
            .clamp(1.0, ctx.sample_rate());
        let bits = ctx.eval_mod(self.spec.bits, line)?.clamp(1.0, 24.0);
        let mix = ctx.eval_mod(self.spec.mix, line)?.clamp(0.0, 1.0);
        let input = pop_frame(stack, line)?;
        stack.push(self.state.process(input, rate, bits, mix));
        Ok(())
    }
}

pub fn compile(
    params: &[(String, String)],
    line: usize,
    ctx: &mut dyn CompileCtx,
) -> Result<Box<dyn DspSpec>> {
    let map = collect_params(params, &["rate", "bits", "mix"], line)?;
    ctx.require_stack(1, line, "crush")?;
    let sr = ctx.sample_rate();
    let rate = mod_or_default(ctx, &map, "rate", sr, line, false)?;
    let bits = mod_or_default(ctx, &map, "bits", 16.0, line, false)?;
    let mix = mod_or_default(ctx, &map, "mix", 1.0, line, false)?;
    Ok(Box::new(CrushSpec {
        rate,
        bits,
        mix,
        line,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crush_quantizes() {
        let mut c = Crush::new(48000.0);
        let out = c.process([0.1234, -0.9], 48000.0, 4.0, 1.0);
        assert!(out.iter().all(|v| v.is_finite()));
        let mut c = Crush::new(48000.0);
        let a = c.process([0.4, 0.4], 100.0, 8.0, 1.0);
        let b = c.process([-0.4, -0.4], 100.0, 8.0, 1.0);
        assert_eq!(a, b, "decimation should hold between updates");
    }
}
