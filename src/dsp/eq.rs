//! One-band peaking EQ plus a cut-only tilt tone filter.

use crate::dsp::{
    collect_params, mod_or_default, pop_frame, CompileCtx, DspProcessor, DspSpec, Frame,
    InstanceCtx, ModId, ProcessCtx, TiltTone,
};
use crate::error::Result;

/// One-band peaking EQ plus a cut-only tilt tone filter.
#[derive(Debug, Clone)]
pub struct Eq {
    sr: f64,
    tilt: TiltTone,
    last_freq: f64,
    last_gain: f64,
    last_q: f64,
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1: [f64; 2],
    z2: [f64; 2],
}

impl Eq {
    pub fn new(sr: f64) -> Self {
        Eq {
            sr,
            tilt: TiltTone::new(sr),
            last_freq: -1.0,
            last_gain: f64::NAN,
            last_q: -1.0,
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
            z1: [0.0; 2],
            z2: [0.0; 2],
        }
    }

    pub fn process(&mut self, input: Frame, freq: f64, gain_db: f64, q: f64, tone: f64) -> Frame {
        if freq != self.last_freq || gain_db != self.last_gain || q != self.last_q {
            let a = 10f64.powf(gain_db / 40.0);
            let w0 = std::f64::consts::TAU * freq / self.sr;
            let alpha = w0.sin() / (2.0 * q);
            let cos_w0 = w0.cos();
            let b0 = 1.0 + alpha * a;
            let b1 = -2.0 * cos_w0;
            let b2 = 1.0 - alpha * a;
            let a0 = 1.0 + alpha / a;
            let a1 = -2.0 * cos_w0;
            let a2 = 1.0 - alpha / a;
            self.last_freq = freq;
            self.last_gain = gain_db;
            self.last_q = q;
            self.b0 = b0 / a0;
            self.b1 = b1 / a0;
            self.b2 = b2 / a0;
            self.a1 = a1 / a0;
            self.a2 = a2 / a0;
        }
        let (b0, b1, b2, a1, a2) = (self.b0, self.b1, self.b2, self.a1, self.a2);
        let mut peaking = [0.0; 2];
        for channel in 0..2 {
            let x = input[channel];
            let y = b0 * x + self.z1[channel];
            self.z1[channel] = b1 * x - a1 * y + self.z2[channel];
            self.z2[channel] = b2 * x - a2 * y;
            peaking[channel] = y;
        }
        self.tilt.process(peaking, tone)
    }
}

#[derive(Debug, Clone, Copy)]
struct EqSpec {
    freq: ModId,
    gain: ModId,
    q: ModId,
    tone: ModId,
    line: usize,
}

impl DspSpec for EqSpec {
    fn instantiate(&self, ctx: &InstanceCtx) -> Box<dyn DspProcessor> {
        Box::new(EqProcessor {
            spec: *self,
            state: Eq::new(ctx.sr),
        })
    }
}

struct EqProcessor {
    spec: EqSpec,
    state: Eq,
}

impl DspProcessor for EqProcessor {
    fn process(&mut self, stack: &mut Vec<Frame>, ctx: &ProcessCtx) -> Result<()> {
        let line = self.spec.line;
        let freq = ctx
            .eval_mod(self.spec.freq, line)?
            .clamp(20.0, 0.45 * ctx.sample_rate());
        let gain = ctx.eval_mod(self.spec.gain, line)?.clamp(-24.0, 24.0);
        let q = ctx.eval_mod(self.spec.q, line)?.clamp(0.1, 20.0);
        let tone = ctx.eval_mod(self.spec.tone, line)?.clamp(-1.0, 1.0);
        let input = pop_frame(stack, line)?;
        stack.push(self.state.process(input, freq, gain, q, tone));
        Ok(())
    }
}

pub fn compile(
    params: &[(String, String)],
    line: usize,
    ctx: &mut dyn CompileCtx,
) -> Result<Box<dyn DspSpec>> {
    let map = collect_params(params, &["freq", "gain", "q", "tone"], line)?;
    ctx.require_stack(1, line, "eq")?;
    let freq = mod_or_default(ctx, &map, "freq", 1000.0, line, false)?;
    let gain = mod_or_default(ctx, &map, "gain", 0.0, line, false)?;
    let q = mod_or_default(ctx, &map, "q", 1.0, line, false)?;
    let tone = mod_or_default(ctx, &map, "tone", 0.0, line, false)?;
    Ok(Box::new(EqSpec {
        freq,
        gain,
        q,
        tone,
        line,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eq_tone_is_exact_bypass_at_zero() {
        let mut eq = Eq::new(48000.0);
        for step in 0..500 {
            let x = (step as f64 * 0.02).sin();
            let y = eq.process([x, x], 1000.0, 0.0, 1.0, 0.0)[0];
            assert!((y - x).abs() < 1e-6, "{y} vs {x}");
        }
    }
}
