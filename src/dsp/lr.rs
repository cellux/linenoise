//! Left/right stereo stack split and merge.

use crate::dsp::{
    collect_params, pop_frame, CompileCtx, DspProcessor, DspSpec, EnvEffect, Frame, InstanceCtx,
    ProcessCtx,
};
use crate::error::Result;

/// `( stereo -- left right )`: split a stereo frame into two mono frames.
#[derive(Debug, Clone, Copy)]
pub struct LrSplit {
    line: usize,
}

impl DspSpec for LrSplit {
    fn stack_effect(&self) -> (i64, i64) {
        (1, 1)
    }

    fn env_effect(&self) -> EnvEffect {
        EnvEffect::SplitOne
    }

    fn instantiate(&self, _ctx: &InstanceCtx) -> Box<dyn DspProcessor> {
        Box::new(LrSplitProcessor { line: self.line })
    }
}

struct LrSplitProcessor {
    line: usize,
}

impl DspProcessor for LrSplitProcessor {
    fn process(&mut self, stack: &mut Vec<Frame>, _ctx: &ProcessCtx) -> Result<()> {
        split(stack, self.line)
    }
}

/// Split the top frame into two mono frames.
fn split(stack: &mut Vec<Frame>, line: usize) -> Result<()> {
    let input = pop_frame(stack, line)?;
    stack.push([input[0], input[0]]);
    stack.push([input[1], input[1]]);
    Ok(())
}

/// `( left right -- stereo )`: merge two mono frames back into a stereo frame.
#[derive(Debug, Clone, Copy)]
pub struct LrMerge {
    line: usize,
}

impl DspSpec for LrMerge {
    fn stack_effect(&self) -> (i64, i64) {
        (2, -1)
    }

    fn env_effect(&self) -> EnvEffect {
        EnvEffect::MergeTwo
    }

    fn instantiate(&self, _ctx: &InstanceCtx) -> Box<dyn DspProcessor> {
        Box::new(LrMergeProcessor { line: self.line })
    }
}

struct LrMergeProcessor {
    line: usize,
}

impl DspProcessor for LrMergeProcessor {
    fn process(&mut self, stack: &mut Vec<Frame>, _ctx: &ProcessCtx) -> Result<()> {
        merge(stack, self.line)
    }
}

/// Merge the top two mono frames into a stereo frame.
fn merge(stack: &mut Vec<Frame>, line: usize) -> Result<()> {
    let right = pop_frame(stack, line)?;
    let left = pop_frame(stack, line)?;
    stack.push([0.5 * (left[0] + left[1]), 0.5 * (right[0] + right[1])]);
    Ok(())
}

pub fn compile_split(
    params: &[(String, String)],
    line: usize,
    ctx: &mut dyn CompileCtx,
) -> Result<Box<dyn DspSpec>> {
    collect_params(params, &[], line)?;
    ctx.require_stack(1, line, "lr.split")?;
    Ok(Box::new(LrSplit { line }))
}

pub fn compile_merge(
    params: &[(String, String)],
    line: usize,
    ctx: &mut dyn CompileCtx,
) -> Result<Box<dyn DspSpec>> {
    collect_params(params, &[], line)?;
    ctx.require_stack(2, line, "lr.merge")?;
    Ok(Box::new(LrMerge { line }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_merge_round_trips() {
        let mut stack = vec![[0.25, -0.75]];
        split(&mut stack, 1).unwrap();
        assert_eq!(stack, vec![[0.25, 0.25], [-0.75, -0.75]]);
        merge(&mut stack, 1).unwrap();
        assert_eq!(stack, vec![[0.25, -0.75]]);
    }
}
