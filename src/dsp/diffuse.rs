//! Stereo all-pass diffuser.

use crate::dsp::{
    collect_params, mod_or_default, pop_frame, CompileCtx, DelayLine, DspProcessor, DspSpec, Frame,
    InstanceCtx, ModId, ProcessCtx,
};
use crate::error::{Error, Result};

const LEFT_MS: [f64; 4] = [4.7, 9.3, 15.1, 22.9];
const RIGHT_MS: [f64; 4] = [5.3, 10.1, 16.3, 24.7];

/// Four cascaded stereo Schroeder all-pass stages.
#[derive(Debug, Clone)]
pub struct Diffuse {
    stages: Vec<DelayLine>,
    len_l: [f64; 4],
    len_r: [f64; 4],
}

impl Diffuse {
    pub fn new(sr: f64, size: f64) -> Self {
        let len_l: [f64; 4] = LEFT_MS.map(|ms| (ms * 0.001 * sr * size).max(1.0));
        let len_r: [f64; 4] = RIGHT_MS.map(|ms| (ms * 0.001 * sr * size).max(1.0));
        let stages = (0..4)
            .map(|stage| {
                let capacity = len_l[stage].max(len_r[stage]).ceil() as usize + 2;
                DelayLine::new(capacity)
            })
            .collect();
        Diffuse {
            stages,
            len_l,
            len_r,
        }
    }

    pub fn process(&mut self, input: Frame, decay: f64, mix: f64) -> Frame {
        let mut wet = input;
        for stage in 0..4 {
            let d = [
                self.stages[stage].read(0, self.len_l[stage]),
                self.stages[stage].read(1, self.len_r[stage]),
            ];
            let v = [wet[0] + decay * d[0], wet[1] + decay * d[1]];
            self.stages[stage].write(v);
            wet = [d[0] - decay * v[0], d[1] - decay * v[1]];
        }
        let mix = mix.clamp(0.0, 1.0);
        [
            (1.0 - mix) * input[0] + mix * wet[0],
            (1.0 - mix) * input[1] + mix * wet[1],
        ]
    }
}

#[derive(Debug, Clone, Copy)]
struct DiffuseSpec {
    size: f64,
    decay: ModId,
    mix: ModId,
    tail: usize,
    line: usize,
}

impl DspSpec for DiffuseSpec {
    fn tail_delay_samples(&self) -> usize {
        self.tail
    }

    fn instantiate(&self, ctx: &InstanceCtx) -> Box<dyn DspProcessor> {
        Box::new(DiffuseProcessor {
            spec: *self,
            state: Diffuse::new(ctx.sr, self.size),
        })
    }
}

struct DiffuseProcessor {
    spec: DiffuseSpec,
    state: Diffuse,
}

impl DspProcessor for DiffuseProcessor {
    fn process(&mut self, stack: &mut Vec<Frame>, ctx: &ProcessCtx) -> Result<()> {
        let line = self.spec.line;
        let decay = ctx.eval_mod(self.spec.decay, line)?;
        if !(-0.85..=0.85).contains(&decay) {
            return Err(Error::at(
                line,
                "diffuse decay must be within [-0.85, 0.85]",
            ));
        }
        let mix = ctx.eval_mod(self.spec.mix, line)?;
        let input = pop_frame(stack, line)?;
        stack.push(self.state.process(input, decay, mix));
        Ok(())
    }
}

pub fn compile(
    params: &[(String, String)],
    line: usize,
    ctx: &mut dyn CompileCtx,
) -> Result<Box<dyn DspSpec>> {
    let map = collect_params(params, &["size", "decay", "mix"], line)?;
    ctx.require_stack(1, line, "diffuse")?;
    let size = match map.get("size") {
        Some(value) => ctx.scalar(value, line)?,
        None => 1.0,
    };
    if !(size.is_finite() && (0.1..=2.0).contains(&size)) {
        return Err(Error::at(line, "diffuse size must be within [0.1, 2]"));
    }
    let decay = mod_or_default(ctx, &map, "decay", 0.6, line, false)?;
    let mix = mod_or_default(ctx, &map, "mix", 1.0, line, false)?;
    let sr = ctx.sample_rate();
    let tail = (0..4)
        .map(|stage| {
            let l = (LEFT_MS[stage] * 0.001 * sr * size).max(1.0).ceil() as usize;
            let r = (RIGHT_MS[stage] * 0.001 * sr * size).max(1.0).ceil() as usize;
            l.max(r)
        })
        .sum();
    Ok(Box::new(DiffuseSpec {
        size,
        decay,
        mix,
        tail,
        line,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn impulse_is_smeared_and_bounded() {
        let mut diffuse = Diffuse::new(48000.0, 1.0);
        let mut nonzero = 0usize;
        for step in 0..48000 {
            let x = if step == 0 { 1.0 } else { 0.0 };
            let y = diffuse.process([x, x], 0.6, 1.0);
            assert!(y.iter().all(|v| v.is_finite() && v.abs() < 2.0));
            if y[0].abs() > 1e-9 {
                nonzero += 1;
            }
        }
        assert!(nonzero > 10, "diffuser did not smear the impulse");
    }
}
