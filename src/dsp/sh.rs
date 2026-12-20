//! Triggered sample-and-hold processor.

use crate::dsp::{
    collect_params, mod_or_default, pop_frame, CompileCtx, DspProcessor, DspSpec, EnvEffect, Frame,
    InstanceCtx, ModId, ProcessCtx,
};
use crate::error::Result;

/// Triggered sample-and-hold.
///
/// `input` is held; a rising edge of the mono downmix of `trig` across
/// `threshold` latches a new value. `prev_trig` starts at `0.0`, so a trigger
/// that begins above threshold latches on sample 0.
#[derive(Debug, Clone)]
pub struct Sh {
    held: [f64; 2],
    prev_trig: f64,
}

impl Default for Sh {
    fn default() -> Self {
        Sh::new()
    }
}

impl Sh {
    pub fn new() -> Self {
        Sh {
            held: [0.0; 2],
            prev_trig: 0.0,
        }
    }

    pub fn process(&mut self, input: Frame, trig: Frame, threshold: f64) -> Frame {
        let t = 0.5 * (trig[0] + trig[1]);
        if self.prev_trig <= threshold && t > threshold {
            self.held = input;
        }
        self.prev_trig = t;
        self.held
    }
}

#[derive(Debug, Clone, Copy)]
struct ShSpec {
    threshold: ModId,
    line: usize,
}

impl DspSpec for ShSpec {
    fn stack_effect(&self) -> (i64, i64) {
        (2, -1)
    }

    fn env_effect(&self) -> EnvEffect {
        EnvEffect::MergeTwo
    }

    fn instantiate(&self, _ctx: &InstanceCtx) -> Box<dyn DspProcessor> {
        Box::new(ShProcessor {
            spec: *self,
            state: Sh::new(),
        })
    }
}

struct ShProcessor {
    spec: ShSpec,
    state: Sh,
}

impl DspProcessor for ShProcessor {
    fn process(&mut self, stack: &mut Vec<Frame>, ctx: &ProcessCtx) -> Result<()> {
        let line = self.spec.line;
        let trig = pop_frame(stack, line)?;
        let input = pop_frame(stack, line)?;
        let threshold = ctx.eval_mod(self.spec.threshold, line)?;
        stack.push(self.state.process(input, trig, threshold));
        Ok(())
    }
}

pub fn compile(
    params: &[(String, String)],
    line: usize,
    ctx: &mut dyn CompileCtx,
) -> Result<Box<dyn DspSpec>> {
    let map = collect_params(params, &["threshold"], line)?;
    ctx.require_stack(2, line, "sh")?;
    let threshold = mod_or_default(ctx, &map, "threshold", 0.0, line, false)?;
    Ok(Box::new(ShSpec { threshold, line }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sh_latches_on_sample_zero_and_rising_edges_only() {
        let mut sh = Sh::new();
        let held = sh.process([0.5, 0.5], [1.0, 1.0], 0.0);
        assert_eq!(held, [0.5, 0.5]);
        let held = sh.process([0.9, 0.9], [1.0, 1.0], 0.0);
        assert_eq!(held, [0.5, 0.5]);
        sh.process([0.9, 0.9], [-1.0, -1.0], 0.0);
        let held = sh.process([0.9, 0.9], [-1.0, -1.0], 0.0);
        assert_eq!(held, [0.5, 0.5]);
        let held = sh.process([0.25, -0.25], [1.0, 1.0], 0.0);
        assert_eq!(held, [0.25, -0.25]);
    }
}
