//! Schroeder delay all-pass.

use crate::dsp::{
    collect_params, mod_duration_or_default, mod_or_default, pop_frame, CompileCtx, DelayLine,
    DspProcessor, DspSpec, Frame, InstanceCtx, ModId, ProcessCtx,
};
use crate::error::{Error, Result};

/// A single-tap Schroeder all-pass.
#[derive(Debug, Clone)]
pub struct Allpass {
    line: DelayLine,
    sr: f64,
    max_samples: f64,
}

impl Allpass {
    pub fn new(sr: f64, max_secs: f64) -> Self {
        let max_samples = (max_secs * sr).max(1.0);
        let capacity = max_samples.ceil() as usize + 4;
        Allpass {
            line: DelayLine::new(capacity),
            sr,
            max_samples,
        }
    }

    pub fn process(&mut self, input: Frame, time: f64, feedback: f64, mix: f64) -> Frame {
        let delay_samples = (time * self.sr).clamp(1.0, self.max_samples);
        let delayed = [
            self.line.read_cubic(0, delay_samples),
            self.line.read_cubic(1, delay_samples),
        ];
        let v = [
            input[0] + feedback * delayed[0],
            input[1] + feedback * delayed[1],
        ];
        let wet = [delayed[0] - feedback * v[0], delayed[1] - feedback * v[1]];
        self.line.write(v);
        [
            (1.0 - mix) * input[0] + mix * wet[0],
            (1.0 - mix) * input[1] + mix * wet[1],
        ]
    }
}

#[derive(Debug, Clone, Copy)]
struct AllpassSpec {
    time: ModId,
    feedback: ModId,
    mix: ModId,
    max_secs: f64,
    tail: usize,
    line: usize,
}

impl DspSpec for AllpassSpec {
    fn tail_delay_samples(&self) -> usize {
        self.tail
    }

    fn instantiate(&self, ctx: &InstanceCtx) -> Box<dyn DspProcessor> {
        Box::new(AllpassProcessor {
            spec: *self,
            state: Allpass::new(ctx.sr, self.max_secs),
        })
    }
}

struct AllpassProcessor {
    spec: AllpassSpec,
    state: Allpass,
}

impl DspProcessor for AllpassProcessor {
    fn process(&mut self, stack: &mut Vec<Frame>, ctx: &ProcessCtx) -> Result<()> {
        let line = self.spec.line;
        let time = ctx.eval_mod(self.spec.time, line)?;
        let feedback = ctx.eval_mod(self.spec.feedback, line)?;
        if !(-0.95..=0.95).contains(&feedback) {
            return Err(Error::at(
                line,
                "allpass feedback must be within [-0.95, 0.95]",
            ));
        }
        let mix = ctx.eval_mod(self.spec.mix, line)?.clamp(0.0, 1.0);
        let input = pop_frame(stack, line)?;
        stack.push(self.state.process(input, time, feedback, mix));
        Ok(())
    }
}

pub fn compile(
    params: &[(String, String)],
    line: usize,
    ctx: &mut dyn CompileCtx,
) -> Result<Box<dyn DspSpec>> {
    let map = collect_params(params, &["time", "feedback", "mix", "max"], line)?;
    ctx.require_stack(1, line, "allpass")?;
    let time = mod_duration_or_default(ctx, &map, "time", 0.005, line)?;
    let feedback = mod_or_default(ctx, &map, "feedback", 0.5, line, false)?;
    let mix = mod_or_default(ctx, &map, "mix", 1.0, line, false)?;
    let static_time = ctx.const_mod_value(time);
    if let Some(t) = static_time {
        if !(0.0001..=2.0).contains(&t) {
            return Err(Error::at(line, "allpass time must be within [0.1ms, 2s]"));
        }
    }
    let max_secs = match map.get("max") {
        Some(value) => {
            let max = ctx.duration(value, line)?;
            if !(max.is_finite() && (0.0001..=2.0).contains(&max)) {
                return Err(Error::at(line, "allpass max must be within [0.1ms, 2s]"));
            }
            if let Some(t) = static_time {
                if max < t {
                    return Err(Error::at(line, "allpass 'max' must be at least 'time'"));
                }
            }
            max
        }
        None => static_time.unwrap_or(0.1),
    };
    let tail = (max_secs * ctx.sample_rate()).max(1.0).ceil() as usize;
    Ok(Box::new(AllpassSpec {
        time,
        feedback,
        mix,
        max_secs,
        tail,
        line,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rms(samples: &[f64]) -> f64 {
        (samples.iter().map(|s| s * s).sum::<f64>() / samples.len() as f64).sqrt()
    }

    #[test]
    fn allpass_is_bounded_flat_and_shifts_phase() {
        let sr = 48000.0;
        for &freq in &[220.0, 937.0, 5113.0] {
            let mut allpass = Allpass::new(sr, 0.1);
            let mut input_tail = Vec::new();
            let mut output_tail = Vec::new();
            let mut diff_energy = 0.0;
            for step in 0..24000 {
                let x = (std::f64::consts::TAU * step as f64 * freq / sr).sin();
                let y = allpass.process([x, x], 0.005, 0.5, 1.0);
                assert!(y.iter().all(|v| v.is_finite() && v.abs() < 2.0));
                if step >= 4800 {
                    input_tail.push(x);
                    output_tail.push(y[0]);
                    diff_energy += (y[0] - x) * (y[0] - x);
                }
            }
            let in_rms = rms(&input_tail);
            let out_rms = rms(&output_tail);
            assert!(
                (out_rms - in_rms).abs() < 0.02,
                "freq {freq}: out RMS {out_rms} != in RMS {in_rms}"
            );
            assert!(diff_energy > 1.0, "freq {freq}: no phase shift");
        }
    }
}
