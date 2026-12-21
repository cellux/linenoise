//! Multi-voice stereo chorus / flanger.

use crate::dsp::{
    balance, collect_params, mod_or_default, pop_frame, CompileCtx, DelayLine, DspProcessor,
    DspSpec, Frame, InstanceCtx, ModId, ProcessCtx,
};
use crate::error::{Error, Result};
use crate::util::wrap_unit;

/// Multi-voice chorus / flanger.
#[derive(Debug, Clone)]
pub struct Chorus {
    inv_sr: f64,
    line: DelayLine,
    delay: f64,
    phase: f64,
    last_voices: usize,
    gains: [(f64, f64); 4],
}

impl Chorus {
    /// `delay_samples` is the central delay in samples.
    pub fn new(sr: f64, delay_samples: f64) -> Self {
        let capacity = (delay_samples * 1.45).ceil() as usize + 4;
        Chorus {
            inv_sr: 1.0 / sr,
            line: DelayLine::new(capacity),
            delay: delay_samples,
            phase: 0.0,
            last_voices: 0,
            gains: [(1.0, 1.0); 4],
        }
    }

    #[allow(clippy::too_many_arguments)]
    #[inline]
    pub fn process(
        &mut self,
        input: Frame,
        voices: usize,
        depth: f64,
        rate: f64,
        feedback: f64,
        level: f64,
    ) -> Frame {
        self.phase = wrap_unit(self.phase + rate * self.inv_sr);
        if level == 0.0 && feedback == 0.0 {
            self.line.write(input);
            return input;
        }
        let n = voices.clamp(1, 4);
        if n != self.last_voices {
            self.last_voices = n;
            for (voice, gain) in self.gains.iter_mut().enumerate().take(n) {
                *gain = if n == 1 {
                    (1.0, 1.0)
                } else {
                    let u = 2.0 * voice as f64 / (n as f64 - 1.0) - 1.0;
                    balance(u)
                };
            }
        }
        let inv_n = 1.0 / n as f64;
        let mut wet = [0.0; 2];
        let mut avg = [0.0; 2];
        for voice in 0..n {
            let p = wrap_unit(self.phase + voice as f64 * inv_n);
            let lfo = (std::f64::consts::TAU * p).sin();
            let delay = (self.delay * (1.0 + 0.45 * depth * lfo)).max(1.0);
            let (lg, rg) = self.gains[voice];
            let tap = [self.line.read(0, delay), self.line.read(1, delay)];
            avg[0] += tap[0];
            avg[1] += tap[1];
            wet[0] += tap[0] * lg;
            wet[1] += tap[1] * rg;
        }
        avg[0] *= inv_n;
        avg[1] *= inv_n;
        wet[0] *= inv_n;
        wet[1] *= inv_n;
        self.line
            .write([input[0] + feedback * avg[0], input[1] + feedback * avg[1]]);
        [input[0] + level * wet[0], input[1] + level * wet[1]]
    }
}

#[derive(Debug, Clone, Copy)]
struct ChorusSpec {
    voices: usize,
    delay_samples: f64,
    depth: ModId,
    rate: ModId,
    feedback: ModId,
    level: ModId,
    line: usize,
}

impl DspSpec for ChorusSpec {
    fn tail_delay_samples(&self) -> usize {
        (self.delay_samples * 1.45).ceil() as usize
    }

    fn instantiate(&self, ctx: &InstanceCtx) -> Box<dyn DspProcessor> {
        Box::new(ChorusProcessor {
            spec: *self,
            state: Chorus::new(ctx.sr, self.delay_samples),
        })
    }
}

struct ChorusProcessor {
    spec: ChorusSpec,
    state: Chorus,
}

impl DspProcessor for ChorusProcessor {
    fn process(&mut self, stack: &mut Vec<Frame>, ctx: &ProcessCtx) -> Result<()> {
        let line = self.spec.line;
        let depth = ctx.eval_mod(self.spec.depth, line)?.clamp(0.0, 1.0);
        let rate = ctx.eval_mod(self.spec.rate, line)?.max(0.0);
        let feedback = ctx.eval_mod(self.spec.feedback, line)?;
        if !(-0.95..=0.95).contains(&feedback) {
            return Err(Error::at(
                line,
                "chorus feedback must be within [-0.95, 0.95]",
            ));
        }
        let level = ctx.eval_mod(self.spec.level, line)?.clamp(0.0, 1.0);
        let input = pop_frame(stack, line)?;
        stack.push(
            self.state
                .process(input, self.spec.voices, depth, rate, feedback, level),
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
        &["voices", "delay", "depth", "rate", "feedback", "level"],
        line,
    )?;
    ctx.require_stack(1, line, "chorus")?;
    let voices = match map.get("voices") {
        Some(value) => ctx.integer(value, line)?,
        None => 2,
    };
    if !(1..=4).contains(&voices) {
        return Err(Error::at(line, "chorus voices must be within [1, 4]"));
    }
    let delay = match map.get("delay") {
        Some(value) => ctx.duration(value, line)?,
        None => 0.01,
    };
    if !(delay.is_finite() && (0.0001..=0.05).contains(&delay)) {
        return Err(Error::at(line, "chorus delay must be within [0.1ms, 50ms]"));
    }
    let depth = mod_or_default(ctx, &map, "depth", 0.0, line, false)?;
    let rate = mod_or_default(ctx, &map, "rate", 0.5, line, false)?;
    let feedback = mod_or_default(ctx, &map, "feedback", 0.0, line, false)?;
    let level = mod_or_default(ctx, &map, "level", 0.0, line, false)?;
    Ok(Box::new(ChorusSpec {
        voices: voices as usize,
        delay_samples: delay * ctx.sample_rate(),
        depth,
        rate,
        feedback,
        level,
        line,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chorus_mixes_wet_and_stays_finite() {
        let mut chorus = Chorus::new(48000.0, 480.0);
        for step in 0..4000 {
            let x = (step as f64 * 0.02).sin();
            let y = chorus.process([x, x], 2, 1.0, 0.5, 0.2, 0.5);
            assert!(y.iter().all(|v| v.is_finite()));
        }
    }
}
