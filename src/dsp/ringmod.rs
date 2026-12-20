//! Ring modulator effect.

use crate::dsp::{
    collect_params, mod_or_default, pop_frame, CompileCtx, DspProcessor, DspSpec, Frame,
    InstanceCtx, ModId, ProcessCtx,
};
use crate::error::Result;
use crate::util::wrap_unit;

/// Ring modulator effect.
#[derive(Debug, Clone)]
pub struct Ringmod {
    sr: f64,
    phase: f64,
}

impl Ringmod {
    pub fn new(sr: f64) -> Self {
        Ringmod { sr, phase: 0.0 }
    }

    pub fn process(&mut self, input: Frame, freq: f64, mix: f64) -> Frame {
        self.phase = wrap_unit(self.phase + freq / self.sr);
        let carrier = (std::f64::consts::TAU * self.phase).sin();
        [
            (1.0 - mix) * input[0] + mix * input[0] * carrier,
            (1.0 - mix) * input[1] + mix * input[1] * carrier,
        ]
    }
}

#[derive(Debug, Clone, Copy)]
struct RingmodSpec {
    freq: ModId,
    mix: ModId,
    line: usize,
}

impl DspSpec for RingmodSpec {
    fn instantiate(&self, ctx: &InstanceCtx) -> Box<dyn DspProcessor> {
        Box::new(RingmodProcessor {
            spec: *self,
            state: Ringmod::new(ctx.sr),
        })
    }
}

struct RingmodProcessor {
    spec: RingmodSpec,
    state: Ringmod,
}

impl DspProcessor for RingmodProcessor {
    fn process(&mut self, stack: &mut Vec<Frame>, ctx: &ProcessCtx) -> Result<()> {
        let line = self.spec.line;
        let freq = ctx.eval_mod(self.spec.freq, line)?.max(0.0);
        let mix = ctx.eval_mod(self.spec.mix, line)?.clamp(0.0, 1.0);
        let input = pop_frame(stack, line)?;
        stack.push(self.state.process(input, freq, mix));
        Ok(())
    }
}

pub fn compile(
    params: &[(String, String)],
    line: usize,
    ctx: &mut dyn CompileCtx,
) -> Result<Box<dyn DspSpec>> {
    let map = collect_params(params, &["freq", "mix"], line)?;
    ctx.require_stack(1, line, "ringmod")?;
    let freq = mod_or_default(ctx, &map, "freq", 440.0, line, false)?;
    let mix = mod_or_default(ctx, &map, "mix", 0.5, line, false)?;
    Ok(Box::new(RingmodSpec { freq, mix, line }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ringmod_at_full_mix_multiplies() {
        let mut r = Ringmod::new(48000.0);
        let y = r.process([0.5, 0.5], 48000.0, 1.0);
        // First sample: carrier = sin(0) = 0.
        assert!(y[0].abs() < 1e-9);
    }
}
