//! Tempo-synced stereo, cross, and ping-pong delay with feedback tone filter.

use crate::dsp::{
    collect_params, mod_or_default, pop_frame, CompileCtx, DelayLine, DspProcessor, DspSpec, Frame,
    InstanceCtx, ModId, ProcessCtx, TiltTone,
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
#[derive(Debug, Clone)]
pub struct Delay {
    line: DelayLine,
    len: [f64; 2],
    tilt: TiltTone,
}

impl Delay {
    /// `len` is the delay length in samples for each channel (clamped >= 1).
    pub fn new(sr: f64, len: [f64; 2]) -> Self {
        let len = [len[0].max(1.0), len[1].max(1.0)];
        let capacity = len[0].max(len[1]).ceil() as usize + 2;
        Delay {
            line: DelayLine::new(capacity),
            len,
            tilt: TiltTone::new(sr),
        }
    }

    pub fn process(
        &mut self,
        input: Frame,
        typ: DelayType,
        feedback: f64,
        tone: f64,
        mix: f64,
    ) -> Frame {
        let delayed = [
            self.line.read(0, self.len[0]),
            self.line.read(1, self.len[1]),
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

#[derive(Debug, Clone, Copy)]
struct DelaySpec {
    typ: DelayType,
    len: [f64; 2],
    feedback: ModId,
    tone: ModId,
    mix: ModId,
    line: usize,
}

impl DspSpec for DelaySpec {
    fn tail_delay_samples(&self) -> usize {
        self.len[0].max(self.len[1]).ceil() as usize
    }

    fn instantiate(&self, ctx: &InstanceCtx) -> Box<dyn DspProcessor> {
        Box::new(DelayProcessor {
            spec: *self,
            state: Delay::new(ctx.sr, [self.len[0].max(1.0), self.len[1].max(1.0)]),
        })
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
        let input = pop_frame(stack, line)?;
        stack.push(
            self.state
                .process(input, self.spec.typ, feedback, tone, mix),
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
        &["type", "time", "spread", "feedback", "tone", "mix"],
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
    // Default base time is a half beat.
    let time = match map.get("time") {
        Some(value) => ctx.duration(value, line)?,
        None => 0.5 * 60.0 / ctx.bpm(),
    };
    if !(time.is_finite() && (0.0001..=10.0).contains(&time)) {
        return Err(Error::at(line, "delay time must be within [0.1ms, 10s]"));
    }
    let spread = match map.get("spread") {
        Some(value) => ctx.duration(value, line)?,
        None => 0.0,
    };
    if !(spread.is_finite() && spread.abs() <= 5.0) {
        return Err(Error::at(line, "delay spread must be within ±5s"));
    }
    let (len_l, len_r) = if spread > 0.0 {
        (time, time + spread)
    } else {
        (time + spread.abs(), time)
    };
    let sr = ctx.sample_rate();
    let feedback = mod_or_default(ctx, &map, "feedback", 0.0, line, false)?;
    let tone = mod_or_default(ctx, &map, "tone", 0.0, line, false)?;
    let mix = mod_or_default(ctx, &map, "mix", 0.0, line, false)?;
    Ok(Box::new(DelaySpec {
        typ,
        len: [len_l * sr, len_r * sr],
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
            out.push(delay.process([x, x], DelayType::Stereo, 0.0, 0.0, 1.0)[0]);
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
            out0.push(no_fb.process([x, x], DelayType::PingPong, 0.0, 0.0, 1.0));
        }
        assert!((out0[10][0] - 1.0).abs() < 1e-9);
        assert!(out0[20][1].abs() < 1e-9);

        let mut fb = Delay::new(48000.0, [10.0, 10.0]);
        let mut out = Vec::new();
        for step in 0..40 {
            let x = if step == 0 { 1.0 } else { 0.0 };
            out.push(fb.process([x, x], DelayType::PingPong, 0.5, 0.0, 1.0));
        }
        assert!((out[10][0] - 1.0).abs() < 1e-9);
        assert!((out[20][1] - 0.5).abs() < 1e-9);
        assert!((out[30][0] - 0.25).abs() < 1e-9);
    }
}
