//! Mid/side stereo stack split and merge.

use crate::dsp::{
    collect_params, pop_frame, CompileCtx, DspProcessor, DspSpec, EnvEffect, Frame, InstanceCtx,
    ProcessCtx,
};
use crate::error::Result;

/// `( stereo -- mid side )`: split a stereo frame into mono mid/side frames
/// (side is the top of the stack).
#[derive(Debug, Clone, Copy)]
pub struct MsSplit {
    line: usize,
}

impl DspSpec for MsSplit {
    fn stack_effect(&self) -> (i64, i64) {
        (1, 1)
    }

    fn env_effect(&self) -> EnvEffect {
        EnvEffect::SplitOne
    }

    fn instantiate(&self, _ctx: &InstanceCtx) -> Box<dyn DspProcessor> {
        Box::new(MsSplitProcessor { line: self.line })
    }
}

struct MsSplitProcessor {
    line: usize,
}

impl DspProcessor for MsSplitProcessor {
    fn process(&mut self, stack: &mut Vec<Frame>, _ctx: &ProcessCtx) -> Result<()> {
        split(stack, self.line)
    }
}

fn split(stack: &mut Vec<Frame>, line: usize) -> Result<()> {
    let input = pop_frame(stack, line)?;
    let mid = 0.5 * (input[0] + input[1]);
    let side = 0.5 * (input[0] - input[1]);
    stack.push([mid, mid]);
    stack.push([side, side]);
    Ok(())
}

/// `( mid side -- stereo )`: merge mono mid/side frames back into stereo.
#[derive(Debug, Clone, Copy)]
pub struct MsMerge {
    line: usize,
}

impl DspSpec for MsMerge {
    fn stack_effect(&self) -> (i64, i64) {
        (2, -1)
    }

    fn env_effect(&self) -> EnvEffect {
        EnvEffect::MergeTwo
    }

    fn instantiate(&self, _ctx: &InstanceCtx) -> Box<dyn DspProcessor> {
        Box::new(MsMergeProcessor { line: self.line })
    }
}

struct MsMergeProcessor {
    line: usize,
}

impl DspProcessor for MsMergeProcessor {
    fn process(&mut self, stack: &mut Vec<Frame>, _ctx: &ProcessCtx) -> Result<()> {
        merge(stack, self.line)
    }
}

fn merge(stack: &mut Vec<Frame>, line: usize) -> Result<()> {
    let side = pop_frame(stack, line)?;
    let mid = pop_frame(stack, line)?;
    let m = 0.5 * (mid[0] + mid[1]);
    let s = 0.5 * (side[0] + side[1]);
    stack.push([m + s, m - s]);
    Ok(())
}

pub fn compile_split(
    params: &[(String, String)],
    line: usize,
    ctx: &mut dyn CompileCtx,
) -> Result<Box<dyn DspSpec>> {
    collect_params(params, &[], line)?;
    ctx.require_stack(1, line, "ms.split")?;
    Ok(Box::new(MsSplit { line }))
}

pub fn compile_merge(
    params: &[(String, String)],
    line: usize,
    ctx: &mut dyn CompileCtx,
) -> Result<Box<dyn DspSpec>> {
    collect_params(params, &[], line)?;
    ctx.require_stack(2, line, "ms.merge")?;
    Ok(Box::new(MsMerge { line }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_close(actual: Frame, expected: Frame) {
        for channel in 0..2 {
            assert!(
                (actual[channel] - expected[channel]).abs() < 1e-12,
                "{actual:?} vs {expected:?}"
            );
        }
    }

    #[test]
    fn split_merge_round_trips() {
        let original = [0.4, -0.2];
        let mut stack = vec![original];
        split(&mut stack, 1).unwrap();
        assert_eq!(stack.len(), 2);
        assert_close(stack[0], [0.1, 0.1]);
        assert_close(stack[1], [0.3, 0.3]);
        merge(&mut stack, 1).unwrap();
        assert_eq!(stack.len(), 1);
        assert_close(stack[0], original);
    }
}
