//! Asymmetric slew limiter / lag processor.

use crate::dsp::{
    collect_params, pop_frame, smoothing_coeff, CompileCtx, DspProcessor, DspSpec, Frame,
    InstanceCtx, ProcessCtx,
};
use crate::error::{Error, Result};

/// Asymmetric slew limiter / lag processor.
///
/// Rise and fall coefficients are precomputed from scalar durations. With both
/// durations zero the processor is an exact identity.
#[derive(Debug, Clone)]
pub struct Slew {
    rise_coeff: f64,
    fall_coeff: f64,
    y: [f64; 2],
}

impl Slew {
    pub fn new(rise: f64, fall: f64, sr: f64) -> Self {
        Slew {
            rise_coeff: smoothing_coeff(rise, sr),
            fall_coeff: smoothing_coeff(fall, sr),
            y: [0.0; 2],
        }
    }

    pub fn process(&mut self, input: Frame) -> Frame {
        for (channel, sample) in input.iter().enumerate() {
            let c = if *sample > self.y[channel] {
                self.rise_coeff
            } else {
                self.fall_coeff
            };
            self.y[channel] = c * self.y[channel] + (1.0 - c) * sample;
        }
        self.y
    }
}

#[derive(Debug, Clone, Copy)]
struct SlewSpec {
    rise: f64,
    fall: f64,
    line: usize,
}

impl DspSpec for SlewSpec {
    fn instantiate(&self, ctx: &InstanceCtx) -> Box<dyn DspProcessor> {
        Box::new(SlewProcessor {
            line: self.line,
            state: Slew::new(self.rise, self.fall, ctx.sr),
        })
    }
}

struct SlewProcessor {
    line: usize,
    state: Slew,
}

impl DspProcessor for SlewProcessor {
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
    let map = collect_params(params, &["rise", "fall"], line)?;
    ctx.require_stack(1, line, "slew")?;
    let rise = match map.get("rise") {
        Some(value) => ctx.duration(value, line)?,
        None => 0.0,
    };
    let fall = match map.get("fall") {
        Some(value) => ctx.duration(value, line)?,
        None => rise,
    };
    if !(rise.is_finite() && rise >= 0.0) {
        return Err(Error::at(line, "slew rise must be a non-negative duration"));
    }
    if !(fall.is_finite() && fall >= 0.0) {
        return Err(Error::at(line, "slew fall must be a non-negative duration"));
    }
    Ok(Box::new(SlewSpec { rise, fall, line }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slew_zero_is_identity() {
        let mut slew = Slew::new(0.0, 0.0, 48000.0);
        for input in [[0.3, -0.7], [1.0, 0.0], [-0.2, 0.9]] {
            assert_eq!(slew.process(input), input);
        }
    }

    #[test]
    fn slew_rises_and_falls_asymmetrically() {
        let mut slew = Slew::new(0.01, 0.05, 48000.0);
        let mut rise = 0.0;
        for _ in 0..240 {
            rise = slew.process([1.0, 1.0])[0];
        }
        let mut fall = rise;
        for _ in 0..240 {
            fall = slew.process([0.0, 0.0])[0];
        }
        assert!(rise > 0.0 && rise < 1.0);
        assert!(fall > 0.0 && fall < rise);
        assert!((rise - (1.0 - smoothing_coeff(0.01, 48000.0).powi(240))).abs() < 1e-9);
    }
}
