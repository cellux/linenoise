//! High-pass DC-offset blocker.

use crate::dsp::{
    collect_params, pop_frame, CompileCtx, DspProcessor, DspSpec, Frame, InstanceCtx, ProcessCtx,
};
use crate::error::{Error, Result};

/// A 1-pole high-pass DC blocker.
#[derive(Debug, Clone)]
pub struct DcBlock {
    r: f64,
    x_prev: [f64; 2],
    y_prev: [f64; 2],
}

impl DcBlock {
    pub fn new(sr: f64, freq: f64) -> Self {
        let fc = freq.min(0.45 * sr);
        let r = (1.0 - std::f64::consts::TAU * fc / sr).clamp(0.0, 0.9999);
        DcBlock {
            r,
            x_prev: [0.0; 2],
            y_prev: [0.0; 2],
        }
    }

    pub fn process(&mut self, input: Frame) -> Frame {
        let mut out = [0.0; 2];
        for channel in 0..2 {
            let x = input[channel];
            let y = x - self.x_prev[channel] + self.r * self.y_prev[channel];
            self.x_prev[channel] = x;
            self.y_prev[channel] = y;
            out[channel] = y;
        }
        out
    }
}

#[derive(Debug, Clone, Copy)]
struct DcBlockSpec {
    freq: f64,
    line: usize,
}

impl DspSpec for DcBlockSpec {
    fn instantiate(&self, ctx: &InstanceCtx) -> Box<dyn DspProcessor> {
        Box::new(DcBlockProcessor {
            state: DcBlock::new(ctx.sr, self.freq),
            line: self.line,
        })
    }
}

struct DcBlockProcessor {
    state: DcBlock,
    line: usize,
}

impl DspProcessor for DcBlockProcessor {
    fn process(&mut self, stack: &mut Vec<Frame>, _ctx: &ProcessCtx) -> Result<()> {
        let input = pop_frame(stack, self.line)?;
        stack.push(self.state.process(input));
        Ok(())
    }
}

pub fn compile(
    params: &[(String, String)],
    line: usize,
    ctx: &mut dyn CompileCtx,
) -> Result<Box<dyn DspSpec>> {
    let map = collect_params(params, &["freq"], line)?;
    ctx.require_stack(1, line, "dcblock")?;
    let freq = match map.get("freq") {
        Some(value) => ctx.scalar(value, line)?,
        None => 20.0,
    };
    if !(freq.is_finite() && (1.0..=200.0).contains(&freq)) {
        return Err(Error::at(line, "dcblock freq must be within [1, 200] Hz"));
    }
    Ok(Box::new(DcBlockSpec { freq, line }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn peak(samples: &[f64]) -> f64 {
        samples.iter().fold(0.0f64, |m, v| m.max(v.abs()))
    }

    #[test]
    fn removes_dc_and_passes_a_sine() {
        let sr = 48000.0;
        let mut dc_block = DcBlock::new(sr, 20.0);
        let mut sine_block = DcBlock::new(sr, 20.0);
        let mut dc = Vec::new();
        let mut sine = Vec::new();
        for step in 0..48000 {
            let tone = (std::f64::consts::TAU * step as f64 * 440.0 / sr).sin();
            dc.push(dc_block.process([1.0, 1.0])[0]);
            sine.push(sine_block.process([tone, tone])[0]);
        }
        assert!(
            dc[dc.len() - 1].abs() < 1e-3,
            "dc leaked: {}",
            dc[dc.len() - 1]
        );
        assert!(
            peak(&sine[1000..]) > 0.99,
            "sine attenuated: {}",
            peak(&sine[1000..])
        );
    }
}
