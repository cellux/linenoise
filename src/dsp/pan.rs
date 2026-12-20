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
        Box::new(*self)
    }
}

impl DspProcessor for PanSpec {
    fn process(&mut self, stack: &mut Vec<Frame>, ctx: &ProcessCtx) -> Result<()> {
        let pos = ctx.eval_mod(self.pos, self.line)?.clamp(-1.0, 1.0);
        let input = pop_frame(stack, self.line)?;
        stack.push(Pan::process(input, pos));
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
