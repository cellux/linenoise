//! Unity-preserving stereo panner.

use crate::dsp::{
    balance, collect_params, mod_or_default, pop_frame, CompileCtx, DspProcessor, DspSpec, Frame,
    InstanceCtx, ModId, ProcessCtx,
};
use crate::error::Result;

/// Stereo pan.
pub struct Pan;

impl Pan {
    pub fn process(input: Frame, pos: f64) -> Frame {
        let (lg, rg) = balance(pos);
        [input[0] * lg, input[1] * rg]
    }
}

#[derive(Debug, Clone, Copy)]
struct PanSpec {
    pos: ModId,
    line: usize,
}

impl DspSpec for PanSpec {
    fn instantiate(&self, _ctx: &InstanceCtx) -> Box<dyn DspProcessor> {
        Box::new(PanProcessor {
            spec: *self,
            last_pos: f64::NAN,
            gains: (1.0, 1.0),
        })
    }
}

struct PanProcessor {
    spec: PanSpec,
    last_pos: f64,
    gains: (f64, f64),
}

impl DspProcessor for PanProcessor {
    fn process(&mut self, stack: &mut Vec<Frame>, ctx: &ProcessCtx) -> Result<()> {
        let pos = ctx
            .eval_mod(self.spec.pos, self.spec.line)?
            .clamp(-1.0, 1.0);
        if pos != self.last_pos {
            self.last_pos = pos;
            self.gains = balance(pos);
        }
        let input = pop_frame(stack, self.spec.line)?;
        stack.push([input[0] * self.gains.0, input[1] * self.gains.1]);
        Ok(())
    }
}

pub fn compile(
    params: &[(String, String)],
    line: usize,
    ctx: &mut dyn CompileCtx,
) -> Result<Box<dyn DspSpec>> {
    let map = collect_params(params, &["pos"], line)?;
    ctx.require_stack(1, line, "pan")?;
    let pos = mod_or_default(ctx, &map, "pos", 0.0, line, false)?;
    Ok(Box::new(PanSpec { pos, line }))
}
