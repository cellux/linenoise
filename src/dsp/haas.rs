//! Haas stereo micro-delay widener.

use crate::dsp::{
    collect_params, mod_duration_or_default, mod_or_default, pop_frame, CompileCtx, DelayLine,
    DspProcessor, DspSpec, Frame, InstanceCtx, ModId, ProcessCtx,
};
use crate::error::Result;

/// A single-tap stereo micro-delay (Haas) widener.
#[derive(Debug, Clone)]
pub struct Haas {
    line: DelayLine,
    sr: f64,
    max_samples: f64,
}

impl Haas {
    pub fn new(sr: f64) -> Self {
        let max_samples = (0.030 * sr).max(1.0);
        let capacity = max_samples.ceil() as usize + 5;
        Haas {
            line: DelayLine::new(capacity),
            sr,
            max_samples,
        }
    }

    pub fn process(&mut self, input: Frame, time: f64, mix: f64) -> Frame {
        // Write before reading so `input` sits one sample behind the head and
        // sub-sample modulation across `time = 0` never reads stale data.
        self.line.write(input);
        let mix = mix.clamp(0.0, 1.0);
        let d = (time.abs() * self.sr).min(self.max_samples);
        let wet = if time > 0.0 {
            [input[0], self.line.read_cubic(1, 1.0 + d)]
        } else if time < 0.0 {
            [self.line.read_cubic(0, 1.0 + d), input[1]]
        } else {
            input
        };
        [
            (1.0 - mix) * input[0] + mix * wet[0],
            (1.0 - mix) * input[1] + mix * wet[1],
        ]
    }
}

#[derive(Debug, Clone, Copy)]
struct HaasSpec {
    time: ModId,
    mix: ModId,
    tail: usize,
    line: usize,
}

impl DspSpec for HaasSpec {
    fn tail_delay_samples(&self) -> usize {
        self.tail
    }

    fn instantiate(&self, ctx: &InstanceCtx) -> Box<dyn DspProcessor> {
        Box::new(HaasProcessor {
            spec: *self,
            state: Haas::new(ctx.sr),
        })
    }
}

struct HaasProcessor {
    spec: HaasSpec,
    state: Haas,
}

impl DspProcessor for HaasProcessor {
    fn process(&mut self, stack: &mut Vec<Frame>, ctx: &ProcessCtx) -> Result<()> {
        let line = self.spec.line;
        let time = ctx.eval_mod(self.spec.time, line)?.clamp(-0.030, 0.030);
        let mix = ctx.eval_mod(self.spec.mix, line)?;
        let input = pop_frame(stack, line)?;
        stack.push(self.state.process(input, time, mix));
        Ok(())
    }
}

pub fn compile(
    params: &[(String, String)],
    line: usize,
    ctx: &mut dyn CompileCtx,
) -> Result<Box<dyn DspSpec>> {
    let map = collect_params(params, &["time", "mix"], line)?;
    ctx.require_stack(1, line, "haas")?;
    let time = mod_duration_or_default(ctx, &map, "time", 0.010, line)?;
    let mix = mod_or_default(ctx, &map, "mix", 1.0, line, false)?;
    let sr = ctx.sample_rate();
    let max_samples = (0.030 * sr).max(1.0);
    let tail = match ctx.const_mod_value(time) {
        Some(t) => (t.abs().min(0.030) * sr).ceil() as usize,
        None => max_samples.ceil() as usize,
    };
    Ok(Box::new(HaasSpec {
        time,
        mix,
        tail,
        line,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positive_time_delays_right_only() {
        let mut haas = Haas::new(48000.0);
        let mut out = Vec::new();
        for step in 0..1000 {
            let x = if step == 0 { 1.0 } else { 0.0 };
            out.push(haas.process([x, x], 0.010, 1.0));
        }
        assert!((out[0][0] - 1.0).abs() < 1e-12, "left should pass");
        assert!(out[0][1].abs() < 1e-12, "right should be delayed");
        let delayed = out.iter().any(|f| f[1].abs() > 0.5);
        assert!(delayed, "right delay never appeared");
    }

    #[test]
    fn zero_time_is_exact_identity() {
        let mut haas = Haas::new(48000.0);
        for step in 0..100 {
            let x = (step as f64 * 0.1).sin();
            assert_eq!(haas.process([x, -x], 0.0, 1.0), [x, -x]);
        }
    }

    #[test]
    fn negative_time_delays_left_only() {
        let mut haas = Haas::new(48000.0);
        let mut out = Vec::new();
        for step in 0..1000 {
            let x = if step == 0 { 1.0 } else { 0.0 };
            out.push(haas.process([x, x], -0.010, 1.0));
        }
        assert!(out[0][0].abs() < 1e-12, "left should be delayed");
        assert!((out[0][1] - 1.0).abs() < 1e-12, "right should pass");
        assert!(
            out[480][0] > 0.5,
            "left echo missing at 480: {}",
            out[480][0]
        );
    }

    #[test]
    fn sweeping_time_across_zero_is_glitch_free() {
        let sr = 48000.0;
        let mut haas = Haas::new(sr);
        let mut prev = [0.0, 0.0];
        for step in 0..4800 {
            let x = (std::f64::consts::TAU * step as f64 * 220.0 / sr).sin();
            // Sweep smoothly from -5 ms through 0 to +5 ms.
            let time = -0.005 + 0.010 * (step as f64 / 4800.0);
            let y = haas.process([x, x], time, 1.0);
            assert!(y[0].is_finite() && y[1].is_finite());
            if step > 1000 {
                // Step-to-step jump on a 220 Hz sine must stay smooth (no stale-read clicks).
                assert!(
                    (y[0] - prev[0]).abs() < 0.1 && (y[1] - prev[1]).abs() < 0.1,
                    "glitch at step {step} (time={time}): {prev:?} -> {y:?}"
                );
            }
            prev = y;
        }
    }
}
