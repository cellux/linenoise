//! Tuned comb filter / Karplus-Strong resonator.

use crate::dsp::{
    collect_params, mod_or_default, pop_frame, CompileCtx, DelayLine, DspProcessor, DspSpec, Frame,
    InstanceCtx, ModId, ProcessCtx,
};
use crate::error::{Error, Result};
use crate::params::midi_to_freq;

/// Which parameter supplies the comb's delay time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CombSource {
    Pitch(ModId),
    Freq(ModId),
    Time(ModId),
}

/// A damped feedback comb filter.
#[derive(Debug, Clone)]
pub struct Comb {
    line: DelayLine,
    lp: [f64; 2],
    sr: f64,
    max_samples: f64,
}

impl Comb {
    pub fn new(sr: f64, max_secs: f64) -> Self {
        let max_samples = (max_secs * sr).max(1.0);
        let capacity = max_samples.ceil() as usize + 4;
        Comb {
            line: DelayLine::new(capacity),
            lp: [0.0; 2],
            sr,
            max_samples,
        }
    }

    pub fn process(
        &mut self,
        input: Frame,
        delay_secs: f64,
        feedback: f64,
        damp: f64,
        mix: f64,
    ) -> Frame {
        let delay_samples = (delay_secs * self.sr).clamp(1.0, self.max_samples);
        let delayed = [
            self.line.read_cubic(0, delay_samples),
            self.line.read_cubic(1, delay_samples),
        ];
        let a = 0.95 * damp.clamp(0.0, 1.0);
        let mut wet = [0.0; 2];
        for channel in 0..2 {
            self.lp[channel] = (1.0 - a) * delayed[channel] + a * self.lp[channel];
            wet[channel] = input[channel] + feedback * self.lp[channel];
        }
        self.line.write(wet);
        [
            (1.0 - mix) * input[0] + mix * wet[0],
            (1.0 - mix) * input[1] + mix * wet[1],
        ]
    }
}

#[derive(Debug, Clone, Copy)]
struct CombSpec {
    source: CombSource,
    feedback: ModId,
    damp: ModId,
    mix: ModId,
    max_secs: f64,
    tail: usize,
    line: usize,
}

impl DspSpec for CombSpec {
    fn tail_delay_samples(&self) -> usize {
        self.tail
    }

    fn instantiate(&self, ctx: &InstanceCtx) -> Box<dyn DspProcessor> {
        Box::new(CombProcessor {
            spec: *self,
            state: Comb::new(ctx.sr, self.max_secs),
        })
    }
}

struct CombProcessor {
    spec: CombSpec,
    state: Comb,
}

impl DspProcessor for CombProcessor {
    fn process(&mut self, stack: &mut Vec<Frame>, ctx: &ProcessCtx) -> Result<()> {
        let line = self.spec.line;
        let sr = ctx.sample_rate();
        let hi = 0.45 * sr;
        let min_hz = 1.0_f64.min(hi);
        let delay_secs = match self.spec.source {
            CombSource::Pitch(id) => {
                let pitch = ctx.eval_mod(id, line)?.clamp(0.0, 127.0);
                1.0 / midi_to_freq(pitch)
            }
            CombSource::Freq(id) => {
                let freq = ctx.eval_mod(id, line)?.clamp(min_hz, hi);
                1.0 / freq
            }
            CombSource::Time(id) => ctx.eval_mod(id, line)?.clamp(0.0, self.spec.max_secs),
        };
        let feedback = ctx.eval_mod(self.spec.feedback, line)?;
        if !(-0.99..=0.99).contains(&feedback) {
            return Err(Error::at(
                line,
                "comb feedback must be within [-0.99, 0.99]",
            ));
        }
        let damp = ctx.eval_mod(self.spec.damp, line)?;
        let mix = ctx.eval_mod(self.spec.mix, line)?.clamp(0.0, 1.0);
        let input = pop_frame(stack, line)?;
        stack.push(self.state.process(input, delay_secs, feedback, damp, mix));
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
        &["pitch", "freq", "time", "feedback", "damp", "mix", "max"],
        line,
    )?;
    ctx.require_stack(1, line, "comb")?;
    let present = ["pitch", "freq", "time"]
        .iter()
        .filter(|key| map.contains_key(*key))
        .count();
    if present > 1 {
        return Err(Error::at(
            line,
            "comb accepts at most one of 'pitch', 'freq', or 'time'",
        ));
    }
    let sr = ctx.sample_rate();
    let hi = 0.45 * sr;
    let min_hz = 1.0_f64.min(hi);

    let mut static_delay: Option<f64> = None;
    let source = match (map.get("pitch"), map.get("freq"), map.get("time")) {
        (Some(value), _, _) => {
            let id = ctx.mod_signal(value, line, true)?;
            if let Some(p) = ctx.const_mod_value(id) {
                static_delay = Some(1.0 / midi_to_freq(p.clamp(0.0, 127.0)));
            }
            CombSource::Pitch(id)
        }
        (_, Some(value), _) => {
            let id = ctx.mod_signal(value, line, false)?;
            if let Some(f) = ctx.const_mod_value(id) {
                static_delay = Some(1.0 / f.clamp(min_hz, hi));
            }
            CombSource::Freq(id)
        }
        (_, _, Some(value)) => {
            let id = ctx.mod_duration(value, line)?;
            if let Some(t) = ctx.const_mod_value(id) {
                if !(t > 0.0 && t <= 2.0) {
                    return Err(Error::at(line, "comb time must be within (0s, 2s]"));
                }
                static_delay = Some(t);
            }
            CombSource::Time(id)
        }
        (None, None, None) => {
            if ctx.in_post() {
                return Err(Error::at(
                    line,
                    "comb requires one of 'pitch', 'freq', or 'time' after bus",
                ));
            }
            let id = ctx.default_voice_pitch(line)?;
            CombSource::Pitch(id)
        }
    };

    let max_secs = match map.get("max") {
        Some(value) => {
            let max = ctx.duration(value, line)?;
            if !(max.is_finite() && (0.001..=2.0).contains(&max)) {
                return Err(Error::at(line, "comb max must be within [1ms, 2s]"));
            }
            if let Some(d) = static_delay {
                if d > max {
                    return Err(Error::at(line, "comb delay exceeds 'max'"));
                }
            }
            max
        }
        None => static_delay.unwrap_or(0.125).clamp(0.001, 2.0),
    };

    let feedback = mod_or_default(ctx, &map, "feedback", 0.5, line, false)?;
    let damp = mod_or_default(ctx, &map, "damp", 0.0, line, false)?;
    let mix = mod_or_default(ctx, &map, "mix", 1.0, line, false)?;
    let tail = (max_secs * sr).max(1.0).ceil() as usize;
    Ok(Box::new(CombSpec {
        source,
        feedback,
        damp,
        mix,
        max_secs,
        tail,
        line,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn impulse_echoes_at_the_delay_period() {
        let sr = 8000.0;
        let period = 0.01; // 80 samples
        let mut comb = Comb::new(sr, 0.05);
        let mut out = Vec::new();
        for step in 0..400 {
            let x = if step == 0 { 1.0 } else { 0.0 };
            out.push(comb.process([x, x], period, 0.5, 0.0, 1.0)[0]);
        }
        assert!((out[0] - 1.0).abs() < 1e-9);
        assert!((out[80] - 0.5).abs() < 1e-6, "echo at 80: {}", out[80]);
        assert!((out[160] - 0.25).abs() < 1e-6, "echo at 160: {}", out[160]);
    }

    #[test]
    fn zero_feedback_is_exact_identity() {
        let mut comb = Comb::new(8000.0, 0.05);
        for step in 0..500 {
            let x = (step as f64 * 0.05).sin();
            assert_eq!(comb.process([x, -x], 0.01, 0.0, 0.0, 1.0), [x, -x]);
        }
    }

    #[test]
    fn negative_feedback_alternates_polarity() {
        let sr = 8000.0;
        let period = 0.01;
        let mut comb = Comb::new(sr, 0.05);
        let mut out = Vec::new();
        for step in 0..400 {
            let x = if step == 0 { 1.0 } else { 0.0 };
            out.push(comb.process([x, x], period, -0.5, 0.0, 1.0)[0]);
        }
        assert!((out[80] + 0.5).abs() < 1e-6, "echo at 80: {}", out[80]);
        assert!((out[160] - 0.25).abs() < 1e-6, "echo at 160: {}", out[160]);
    }

    #[test]
    fn damp_attenuates_high_frequencies_while_keeping_fundamental() {
        let sr = 48000.0;
        let period = 1.0 / 220.0;
        let mut bright = Comb::new(sr, 0.05);
        let mut damped = Comb::new(sr, 0.05);
        let mut bright_diff = 0.0;
        let mut damped_diff = 0.0;
        let mut damped_energy = 0.0;
        let mut prev_b = 0.0;
        let mut prev_d = 0.0;
        for step in 0..12000 {
            let x = if step == 0 { 1.0 } else { 0.0 };
            let b = bright.process([x, x], period, 0.9, 0.0, 1.0)[0];
            let d = damped.process([x, x], period, 0.9, 1.0, 1.0)[0];
            if step > 2000 {
                bright_diff += (b - prev_b).powi(2);
                damped_diff += (d - prev_d).powi(2);
                damped_energy += d * d;
            }
            prev_b = b;
            prev_d = d;
        }
        assert!(
            damped_diff < bright_diff * 0.25,
            "damp did not attenuate highs: {damped_diff} vs {bright_diff}"
        );
        assert!(
            damped_energy > 1e-4,
            "damp=1.0 killed the fundamental completely: {damped_energy}"
        );
    }
}
