//! Tempo-synced stereo, cross, and ping-pong delay with feedback tone filter.

use crate::dsp::{
    collect_params, mod_duration_or_default, mod_or_default, pop_frame, CompileCtx, DelayLine,
    DspProcessor, DspSpec, Frame, InstanceCtx, ModId, ProcessCtx, TiltTone,
};
use crate::error::{Error, Result};

/// Tempo delay routing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DelayType {
    Stereo,
    Cross,
    PingPong,
}

impl DelayType {
    pub fn parse(name: &str) -> Option<DelayType> {
        match name {
            "stereo" => Some(DelayType::Stereo),
            "cross" => Some(DelayType::Cross),
            "pingpong" => Some(DelayType::PingPong),
            _ => None,
        }
    }
}

/// Stereo delay with an interpolated ring buffer.
///
/// A static delay reads with linear interpolation for backwards-compatible
/// output, while a modulated delay reads with cubic interpolation for smooth
/// pitch-shifted sweeps.
#[derive(Debug, Clone)]
pub struct Delay {
    line: DelayLine,
    dynamic: bool,
    tilt: TiltTone,
}

impl Delay {
    /// A static delay with fixed per-channel lengths in samples.
    pub fn new(sr: f64, len: [f64; 2]) -> Self {
        let len = [len[0].max(1.0), len[1].max(1.0)];
        let capacity = len[0].max(len[1]).ceil() as usize + 2;
        Delay {
            line: DelayLine::new(capacity),
            dynamic: false,
            tilt: TiltTone::new(sr),
        }
    }

    /// A modulated delay whose buffer is sized for `max_secs` seconds.
    pub fn new_dynamic(sr: f64, max_secs: f64) -> Self {
        let max_samples = (max_secs * sr).max(1.0);
        let capacity = max_samples.ceil() as usize + 4;
        Delay {
            line: DelayLine::new(capacity),
            dynamic: true,
            tilt: TiltTone::new(sr),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn process(
        &mut self,
        input: Frame,
        delays: [f64; 2],
        typ: DelayType,
        feedback: f64,
        tone: f64,
        mix: f64,
    ) -> Frame {
        let delayed = [
            read_delay(self.dynamic, &self.line, 0, delays[0]),
            read_delay(self.dynamic, &self.line, 1, delays[1]),
        ];
        // The cut-only tone filter sits inside the feedback path, so the
        // feedback gain never exceeds `feedback`.
        let tuned = self.tilt.process(delayed, tone);
        let write = match typ {
            DelayType::Stereo => [
                input[0] + feedback * tuned[0],
                input[1] + feedback * tuned[1],
            ],
            DelayType::Cross => [
                input[0] + feedback * tuned[1],
                input[1] + feedback * tuned[0],
            ],
            DelayType::PingPong => {
                let mono = 0.5 * (input[0] + input[1]);
                [mono + feedback * tuned[1], feedback * tuned[0]]
            }
        };
        self.line.write(write);
        [
            (1.0 - mix) * input[0] + mix * delayed[0],
            (1.0 - mix) * input[1] + mix * delayed[1],
        ]
    }
}

/// Read a delay tap with linear or cubic interpolation.
#[inline]
fn read_delay(dynamic: bool, line: &DelayLine, channel: usize, delay: f64) -> f64 {
    if dynamic {
        line.read_cubic(channel, delay)
    } else {
        line.read(channel, delay)
    }
}

/// How the delay time is resolved at runtime.
#[derive(Debug, Clone, Copy)]
enum DelayMode {
    /// Constant delay: fixed per-channel lengths in samples, linear read.
    Static { len: [f64; 2], tail: usize },
    /// Modulated delay: cubic read over a buffer sized for `max_secs`.
    Dynamic {
        time: ModId,
        max_secs: f64,
        spread: f64,
        max_samples: f64,
        tail: usize,
    },
}

#[derive(Debug, Clone, Copy)]
struct DelaySpec {
    typ: DelayType,
    mode: DelayMode,
    feedback: ModId,
    tone: ModId,
    mix: ModId,
    line: usize,
}

impl DspSpec for DelaySpec {
    fn tail_delay_samples(&self) -> usize {
        match self.mode {
            DelayMode::Static { tail, .. } => tail,
            DelayMode::Dynamic { tail, .. } => tail,
        }
    }

    fn instantiate(&self, ctx: &InstanceCtx) -> Box<dyn DspProcessor> {
        let state = match self.mode {
            DelayMode::Static { len, .. } => Delay::new(ctx.sr, len),
            DelayMode::Dynamic {
                max_secs, spread, ..
            } => Delay::new_dynamic(ctx.sr, max_secs + spread.abs()),
        };
        Box::new(DelayProcessor { spec: *self, state })
    }
}

struct DelayProcessor {
    spec: DelaySpec,
    state: Delay,
}

impl DspProcessor for DelayProcessor {
    fn process(&mut self, stack: &mut Vec<Frame>, ctx: &ProcessCtx) -> Result<()> {
        let line = self.spec.line;
        let feedback = ctx.eval_mod(self.spec.feedback, line)?;
        if !(0.0..=0.99).contains(&feedback) {
            return Err(Error::at(line, "delay feedback must be within [0, 0.99]"));
        }
        let tone = ctx.eval_mod(self.spec.tone, line)?.clamp(-1.0, 1.0);
        let mix = ctx.eval_mod(self.spec.mix, line)?.clamp(0.0, 1.0);
        let delays = match self.spec.mode {
            DelayMode::Static { len, .. } => len,
            DelayMode::Dynamic {
                time,
                max_secs,
                spread,
                max_samples,
                ..
            } => {
                let t = ctx.eval_mod(time, line)?.clamp(0.0001, max_secs);
                let left = (t + (-spread).max(0.0)) * ctx.sample_rate();
                let right = (t + spread.max(0.0)) * ctx.sample_rate();
                [left.clamp(1.0, max_samples), right.clamp(1.0, max_samples)]
            }
        };
        let input = pop_frame(stack, line)?;
        stack.push(
            self.state
                .process(input, delays, self.spec.typ, feedback, tone, mix),
        );
        Ok(())
    }
}

pub fn compile(
    params: &[(String, String)],
    line: usize,
    ctx: &mut dyn CompileCtx,
) -> Result<Box<dyn DspSpec>> {
    let map = collect_params(
        params,
        &["type", "time", "max", "spread", "feedback", "tone", "mix"],
        line,
    )?;
    ctx.require_stack(1, line, "delay")?;
    let typ = match map.get("type") {
        Some(value) => {
            let expanded = ctx.expand_plain(value, line)?;
            DelayType::parse(&expanded)
                .ok_or_else(|| Error::at(line, format!("unknown delay type '{}'", expanded)))?
        }
        None => DelayType::Stereo,
    };
    let bpm = ctx.bpm();
    let time = mod_duration_or_default(ctx, &map, "time", 0.5 * 60.0 / bpm, line)?;
    let spread = match map.get("spread") {
        Some(value) => ctx.duration(value, line)?,
        None => 0.0,
    };
    if !(spread.is_finite() && spread.abs() <= 5.0) {
        return Err(Error::at(line, "delay spread must be within ±5s"));
    }
    let max_param = match map.get("max") {
        Some(value) => {
            let max = ctx.duration(value, line)?;
            if !(max.is_finite() && (0.0001..=10.0).contains(&max)) {
                return Err(Error::at(line, "delay max must be within [0.1ms, 10s]"));
            }
            Some(max)
        }
        None => None,
    };
    let static_time = ctx.const_mod_value(time);
    let sr = ctx.sample_rate();
    let mode = match static_time {
        Some(t) => {
            if !(0.0001..=10.0).contains(&t) {
                return Err(Error::at(line, "delay time must be within [0.1ms, 10s]"));
            }
            if let Some(max) = max_param {
                if max < t {
                    return Err(Error::at(line, "delay 'max' must be at least 'time'"));
                }
            }
            let len_l = t + (-spread).max(0.0);
            let len_r = t + spread.max(0.0);
            let len = [(len_l * sr).max(1.0), (len_r * sr).max(1.0)];
            let tail = len[0].max(len[1]).ceil() as usize;
            DelayMode::Static { len, tail }
        }
        None => {
            let max_secs = max_param.unwrap_or(2.0);
            let max_samples = ((max_secs + spread.abs()) * sr).max(1.0);
            let tail = max_samples.ceil() as usize;
            DelayMode::Dynamic {
                time,
                max_secs,
                spread,
                max_samples,
                tail,
            }
        }
    };
    let feedback = mod_or_default(ctx, &map, "feedback", 0.0, line, false)?;
    let tone = mod_or_default(ctx, &map, "tone", 0.0, line, false)?;
    let mix = mod_or_default(ctx, &map, "mix", 0.0, line, false)?;
    Ok(Box::new(DelaySpec {
        typ,
        mode,
        feedback,
        tone,
        mix,
        line,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delay_produces_an_echo() {
        let mut delay = Delay::new(48000.0, [100.0, 100.0]);
        let mut out = Vec::new();
        for step in 0..400 {
            let x = if step == 0 { 1.0 } else { 0.0 };
            out.push(delay.process([x, x], [100.0, 100.0], DelayType::Stereo, 0.0, 0.0, 1.0)[0]);
        }
        assert!(out[0].abs() < 1e-9);
        assert!((out[100] - 1.0).abs() < 0.1, "echo at 100: {}", out[100]);
    }

    #[test]
    fn pingpong_delay_scales_bounces_by_feedback() {
        let mut no_fb = Delay::new(48000.0, [10.0, 10.0]);
        let mut out0 = Vec::new();
        for step in 0..40 {
            let x = if step == 0 { 1.0 } else { 0.0 };
            out0.push(no_fb.process([x, x], [10.0, 10.0], DelayType::PingPong, 0.0, 0.0, 1.0));
        }
        assert!((out0[10][0] - 1.0).abs() < 1e-9);
        assert!(out0[20][1].abs() < 1e-9);

        let mut fb = Delay::new(48000.0, [10.0, 10.0]);
        let mut out = Vec::new();
        for step in 0..40 {
            let x = if step == 0 { 1.0 } else { 0.0 };
            out.push(fb.process([x, x], [10.0, 10.0], DelayType::PingPong, 0.5, 0.0, 1.0));
        }
        assert!((out[10][0] - 1.0).abs() < 1e-9);
        assert!((out[20][1] - 0.5).abs() < 1e-9);
        assert!((out[30][0] - 0.25).abs() < 1e-9);
    }

    #[test]
    fn static_and_dynamic_reads_agree_for_a_fixed_delay() {
        let mut stat = Delay::new(48000.0, [50.0, 50.0]);
        let mut dyn_delay = Delay::new_dynamic(48000.0, 0.5);
        for step in 0..200 {
            let x = (step as f64 * 0.1).sin();
            let a = stat.process([x, x], [50.0, 50.0], DelayType::Stereo, 0.3, 0.0, 0.5);
            let b = dyn_delay.process([x, x], [50.0, 50.0], DelayType::Stereo, 0.3, 0.0, 0.5);
            assert!((a[0] - b[0]).abs() < 1e-9, "step {step}: {a:?} vs {b:?}");
        }
    }

    #[test]
    fn dynamic_delay_with_spread_does_not_wrap_buffer() {
        // `max = 10ms` (80 samples at 8 kHz) with `spread = 10ms` requires a
        // buffer covering `max + |spread| = 20ms` (160 samples).
        let sr = 8000.0;
        let mut delay = Delay::new_dynamic(sr, 0.020);
        let mut out = Vec::new();
        for step in 0..240 {
            let x = if step == 0 { 1.0 } else { 0.0 };
            out.push(delay.process([x, x], [80.0, 160.0], DelayType::Stereo, 0.0, 0.0, 1.0));
        }
        assert!((out[80][0] - 1.0).abs() < 1e-6, "left echo: {}", out[80][0]);
        assert!(
            out[80][1].abs() < 1e-6,
            "right leaked early: {}",
            out[80][1]
        );
        assert!(
            (out[160][1] - 1.0).abs() < 1e-6,
            "right echo: {}",
            out[160][1]
        );
    }
}
