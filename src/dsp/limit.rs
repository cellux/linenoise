//! Lookahead brickwall peak limiter.

use std::collections::VecDeque;

use crate::dsp::{
    collect_params, db_to_lin, mod_or_default, pop_frame, smoothing_coeff, CompileCtx,
    DspProcessor, DspSpec, Frame, InstanceCtx, ModId, ProcessCtx,
};
use crate::error::{Error, Result};

/// Linear `limit ceiling`/`gain` bounds (`[-60db, 0db]` and `[-24db, +36db]`).
const CEIL_MIN: f64 = 0.001; // 10^(-60/20)
const GAIN_MIN: f64 = 0.063_095_734_448_019_33; // 10^(-24/20)
const GAIN_MAX: f64 = 63.095_734_448_019_33; // 10^(36/20)

/// Lookahead peak limiter with a sliding-window maximum and moving-average
/// gain ramp.
#[derive(Debug, Clone)]
pub struct Limit {
    lookahead: usize,
    rel_coeff: f64,
    sample: usize,
    buf: Vec<Frame>,
    pos: usize,
    window: VecDeque<(usize, f64)>,
    ma: Vec<f64>,
    ma_sum: f64,
    ma_pos: usize,
    env: f64,
}

impl Limit {
    pub fn new(sr: f64, lookahead_samples: usize, release: f64) -> Self {
        let window_len = lookahead_samples + 1;
        Limit {
            lookahead: lookahead_samples,
            rel_coeff: smoothing_coeff(release, sr),
            sample: 0,
            buf: vec![[0.0; 2]; lookahead_samples],
            pos: 0,
            window: VecDeque::new(),
            ma: vec![1.0; window_len],
            ma_sum: window_len as f64,
            ma_pos: 0,
            env: 1.0,
        }
    }

    pub fn process(&mut self, input: Frame, ceiling: f64, gain: f64) -> Frame {
        let sample = self.sample;
        self.sample += 1;
        let gain_lin = if gain.is_finite() {
            gain.clamp(GAIN_MIN, GAIN_MAX)
        } else {
            GAIN_MIN
        };
        let driven = [input[0] * gain_lin, input[1] * gain_lin];
        let ceil_lin = if ceiling.is_finite() {
            ceiling.clamp(CEIL_MIN, 1.0)
        } else {
            CEIL_MIN
        };
        let p = driven[0].abs().max(driven[1].abs());

        if self.lookahead == 0 {
            let target = if p > ceil_lin { ceil_lin / p } else { 1.0 };
            self.env = if target < self.env {
                target
            } else {
                self.rel_coeff * self.env + (1.0 - self.rel_coeff) * target
            };
            return [
                (driven[0] * self.env).clamp(-ceil_lin, ceil_lin),
                (driven[1] * self.env).clamp(-ceil_lin, ceil_lin),
            ];
        }

        let delayed = self.buf[self.pos];
        self.buf[self.pos] = driven;
        self.pos = (self.pos + 1) % self.buf.len();

        while let Some(&(index, _)) = self.window.front() {
            if index + self.lookahead < sample {
                self.window.pop_front();
            } else {
                break;
            }
        }
        while let Some(&(_, value)) = self.window.back() {
            if value <= p {
                self.window.pop_back();
            } else {
                break;
            }
        }
        self.window.push_back((sample, p));
        let p_max = self.window.front().map(|&(_, value)| value).unwrap_or(p);
        let target = if p_max > ceil_lin {
            ceil_lin / p_max
        } else {
            1.0
        };

        let window_len = self.ma.len();
        self.ma_sum += target - self.ma[self.ma_pos];
        self.ma[self.ma_pos] = target;
        self.ma_pos = (self.ma_pos + 1) % window_len;
        if self.ma_pos == 0 {
            self.ma_sum = self.ma.iter().sum();
        }
        let smoothed = self.ma_sum / window_len as f64;
        self.env = if smoothed < self.env {
            smoothed
        } else {
            self.rel_coeff * self.env + (1.0 - self.rel_coeff) * smoothed
        };
        [
            (delayed[0] * self.env).clamp(-ceil_lin, ceil_lin),
            (delayed[1] * self.env).clamp(-ceil_lin, ceil_lin),
        ]
    }
}

#[derive(Debug, Clone, Copy)]
struct LimitSpec {
    ceiling: ModId,
    gain: ModId,
    release: f64,
    lookahead_samples: usize,
    line: usize,
}

impl DspSpec for LimitSpec {
    fn tail_delay_samples(&self) -> usize {
        self.lookahead_samples
    }

    fn instantiate(&self, ctx: &InstanceCtx) -> Box<dyn DspProcessor> {
        Box::new(LimitProcessor {
            spec: *self,
            state: Limit::new(ctx.sr, self.lookahead_samples, self.release),
        })
    }
}

struct LimitProcessor {
    spec: LimitSpec,
    state: Limit,
}

impl DspProcessor for LimitProcessor {
    fn process(&mut self, stack: &mut Vec<Frame>, ctx: &ProcessCtx) -> Result<()> {
        let line = self.spec.line;
        let ceiling = ctx.eval_mod(self.spec.ceiling, line)?;
        let gain = ctx.eval_mod(self.spec.gain, line)?;
        let input = pop_frame(stack, line)?;
        stack.push(self.state.process(input, ceiling, gain));
        Ok(())
    }
}

pub fn compile(
    params: &[(String, String)],
    line: usize,
    ctx: &mut dyn CompileCtx,
) -> Result<Box<dyn DspSpec>> {
    let map = collect_params(params, &["ceiling", "gain", "release", "lookahead"], line)?;
    ctx.require_stack(1, line, "limit")?;
    let ceiling = mod_or_default(ctx, &map, "ceiling", db_to_lin(-0.1), line, false)?;
    let gain = mod_or_default(ctx, &map, "gain", 1.0, line, false)?;
    let release = match map.get("release") {
        Some(value) => ctx.duration(value, line)?,
        None => 0.050,
    };
    if !(release.is_finite() && release >= 0.0) {
        return Err(Error::at(
            line,
            "limit release must be a finite non-negative duration",
        ));
    }
    let lookahead = match map.get("lookahead") {
        Some(value) => ctx.duration(value, line)?,
        None => 0.002,
    };
    if !(lookahead.is_finite() && (0.0..=0.020).contains(&lookahead)) {
        return Err(Error::at(line, "limit lookahead must be within [0s, 20ms]"));
    }
    let lookahead_samples = (lookahead * ctx.sample_rate()).round() as usize;
    Ok(Box::new(LimitSpec {
        ceiling,
        gain,
        release,
        lookahead_samples,
        line,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn peak(samples: &[f64]) -> f64 {
        samples.iter().fold(0.0f64, |m, v| m.max(v.abs()))
    }

    #[test]
    fn output_never_exceeds_the_ceiling() {
        for lookahead in [0usize, 96] {
            let mut limiter = Limit::new(48000.0, lookahead, 0.05);
            let mut out = Vec::new();
            for step in 0..48000 {
                let x = 3.0 * (std::f64::consts::TAU * step as f64 * 220.0 / 48000.0).sin();
                out.push(limiter.process([x, x], db_to_lin(-0.1), 1.0)[0]);
            }
            let ceiling = db_to_lin(-0.1);
            assert!(
                peak(&out) <= ceiling + 1e-9,
                "lookahead {lookahead}: peak {} > {ceiling}",
                peak(&out)
            );
        }
    }

    #[test]
    fn zero_lookahead_is_instant_but_bounded() {
        let mut limiter = Limit::new(48000.0, 0, 0.001);
        let first = limiter.process([2.0, 2.0], 1.0, 1.0);
        assert!(first[0].abs() <= 1.0);
    }

    #[test]
    fn lookahead_ramps_gain_smoothly_before_a_step_impulse() {
        let lookahead = 8usize;
        let mut limiter = Limit::new(48000.0, lookahead, 0.05);
        // Prime the buffer with a constant 0.5 signal so we can observe the
        // gain envelope ramping down smoothly ahead of a hot step at `n = 20`.
        let mut out = Vec::new();
        for step in 0..40 {
            let x = if step < 20 { 0.5 } else { 2.0 };
            out.push(limiter.process([x, x], 1.0, 1.0)[0]);
        }
        // Output at `step = 20..20+lookahead` still carries the delayed 0.5
        // samples, which must attenuate progressively before the hot sample
        // exits at `step = 20 + lookahead`.
        let before_ramp = out[19];
        let mid_ramp = out[20 + lookahead / 2];
        let at_step = out[20 + lookahead];
        assert!((before_ramp - 0.5).abs() < 1e-9, "before={before_ramp}");
        assert!(
            mid_ramp < before_ramp && mid_ramp > 0.25,
            "expected smooth pre-ramp: before={before_ramp}, mid={mid_ramp}"
        );
        assert!(
            at_step <= 1.0 + 1e-9 && (at_step - 1.0).abs() < 1e-6,
            "at_step={at_step}"
        );
    }

    #[test]
    fn dynamic_ceiling_is_respected() {
        let mut limiter = Limit::new(48000.0, 16, 0.05);
        for step in 0..200 {
            let ceiling = if step < 100 { 1.0 } else { db_to_lin(-6.0) };
            let y = limiter.process([1.5, -1.5], ceiling, 1.0);
            let ceil_lin = ceiling;
            assert!(
                y[0].abs() <= ceil_lin + 1e-9 && y[1].abs() <= ceil_lin + 1e-9,
                "step {step}: {y:?} exceeded {ceil_lin}"
            );
        }
    }

    #[test]
    fn direct_out_of_range_controls_clamp_without_nan() {
        let mut limiter = Limit::new(48000.0, 16, 0.05);
        for (ceiling, gain) in [(0.0, 0.0), (-1.0, -1.0), (f64::NAN, 1e9), (1e9, f64::NAN)] {
            for _ in 0..500 {
                let y = limiter.process([0.5, -0.5], ceiling, gain);
                assert!(y[0].is_finite() && y[1].is_finite(), "{ceiling}/{gain}: {y:?}");
            }
        }
    }
}
