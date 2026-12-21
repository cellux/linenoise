//! One-band peaking EQ plus a cut-only tilt tone filter.

use crate::dsp::{
    collect_params, mod_or_default, pop_frame, CompileCtx, DspProcessor, DspSpec, Frame,
    InstanceCtx, ModId, ProcessCtx, TiltTone,
};
use crate::error::{Error, Result};

/// Linear `eq gain` bounds, equivalent to `[-24db, +24db]`.
const EQ_GAIN_MIN: f64 = 0.063_095_734_448_019_33; // 10^(-24/20)
const EQ_GAIN_MAX: f64 = 15.848_931_924_611_133; // 10^(24/20)

/// EQ filter topology.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EqType {
    Peak,
    LowShelf,
    HighShelf,
}

impl EqType {
    pub fn parse(name: &str) -> Option<EqType> {
        match name {
            "peak" => Some(EqType::Peak),
            "lowshelf" => Some(EqType::LowShelf),
            "highshelf" => Some(EqType::HighShelf),
            _ => None,
        }
    }
}

/// One-band EQ plus a cut-only tilt tone filter.
#[derive(Debug, Clone)]
pub struct Eq {
    sr: f64,
    tilt: TiltTone,
    last_freq: f64,
    last_gain: f64,
    last_q: f64,
    last_type: EqType,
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
            last_type: EqType::Peak,
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
            z1: [0.0; 2],
            z2: [0.0; 2],
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn process(
        &mut self,
        input: Frame,
        freq: f64,
        gain: f64,
        q: f64,
        tone: f64,
        typ: EqType,
    ) -> Frame {
        // Clamp before the cache check so an out-of-range direct call does not
        // defeat the cache and recompute coefficients on every sample, and
        // cannot feed `<= 0.0` or `NaN` into `sqrt`.
        let gain = if gain.is_finite() {
            gain.clamp(EQ_GAIN_MIN, EQ_GAIN_MAX)
        } else {
            EQ_GAIN_MIN
        };
        if freq != self.last_freq
            || gain != self.last_gain
            || q != self.last_q
            || typ != self.last_type
        {
            let a = gain.sqrt();
            let w0 = std::f64::consts::TAU * freq / self.sr;
            let alpha = w0.sin() / (2.0 * q);
            let cos_w0 = w0.cos();
            let (b0, b1, b2, a0, a1, a2) = match typ {
                EqType::Peak => {
                    let b0 = 1.0 + alpha * a;
                    let b1 = -2.0 * cos_w0;
                    let b2 = 1.0 - alpha * a;
                    let a0 = 1.0 + alpha / a;
                    let a1 = -2.0 * cos_w0;
                    let a2 = 1.0 - alpha / a;
                    (b0, b1, b2, a0, a1, a2)
                }
                EqType::LowShelf => {
                    let two = 2.0 * a.sqrt() * alpha;
                    let b0 = a * ((a + 1.0) - (a - 1.0) * cos_w0 + two);
                    let b1 = 2.0 * a * ((a - 1.0) - (a + 1.0) * cos_w0);
                    let b2 = a * ((a + 1.0) - (a - 1.0) * cos_w0 - two);
                    let a0 = (a + 1.0) + (a - 1.0) * cos_w0 + two;
                    let a1 = -2.0 * ((a - 1.0) + (a + 1.0) * cos_w0);
                    let a2 = (a + 1.0) + (a - 1.0) * cos_w0 - two;
                    (b0, b1, b2, a0, a1, a2)
                }
                EqType::HighShelf => {
                    let two = 2.0 * a.sqrt() * alpha;
                    let b0 = a * ((a + 1.0) + (a - 1.0) * cos_w0 + two);
                    let b1 = -2.0 * a * ((a - 1.0) + (a + 1.0) * cos_w0);
                    let b2 = a * ((a + 1.0) + (a - 1.0) * cos_w0 - two);
                    let a0 = (a + 1.0) - (a - 1.0) * cos_w0 + two;
                    let a1 = 2.0 * ((a - 1.0) - (a + 1.0) * cos_w0);
                    let a2 = (a + 1.0) - (a - 1.0) * cos_w0 - two;
                    (b0, b1, b2, a0, a1, a2)
                }
            };
            self.last_freq = freq;
            self.last_gain = gain;
            self.last_q = q;
            self.last_type = typ;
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
    typ: EqType,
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
        let hi = 0.45 * ctx.sample_rate();
        let freq = ctx
            .eval_mod(self.spec.freq, line)?
            .clamp(20.0_f64.min(hi), hi);
        let gain = ctx
            .eval_mod(self.spec.gain, line)?
            .clamp(EQ_GAIN_MIN, EQ_GAIN_MAX);
        let q = ctx.eval_mod(self.spec.q, line)?.clamp(0.1, 20.0);
        let tone = ctx.eval_mod(self.spec.tone, line)?.clamp(-1.0, 1.0);
        let input = pop_frame(stack, line)?;
        stack.push(
            self.state
                .process(input, freq, gain, q, tone, self.spec.typ),
        );
        Ok(())
    }
}

pub fn compile(
    params: &[(String, String)],
    line: usize,
    ctx: &mut dyn CompileCtx,
) -> Result<Box<dyn DspSpec>> {
    let map = collect_params(params, &["type", "freq", "gain", "q", "tone"], line)?;
    ctx.require_stack(1, line, "eq")?;
    let typ = match map.get("type") {
        Some(value) => {
            let expanded = ctx.expand_plain(value, line)?;
            EqType::parse(&expanded)
                .ok_or_else(|| Error::at(line, format!("unknown eq type '{}'", expanded)))?
        }
        None => EqType::Peak,
    };
    let freq = mod_or_default(ctx, &map, "freq", 1000.0, line, false)?;
    let gain = mod_or_default(ctx, &map, "gain", 1.0, line, false)?;
    let q = mod_or_default(ctx, &map, "q", 1.0, line, false)?;
    let tone = mod_or_default(ctx, &map, "tone", 0.0, line, false)?;
    Ok(Box::new(EqSpec {
        typ,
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
    use crate::dsp::db_to_lin;

    #[test]
    fn eq_tone_is_exact_bypass_at_zero() {
        let mut eq = Eq::new(48000.0);
        for step in 0..500 {
            let x = (step as f64 * 0.02).sin();
            let y = eq.process([x, x], 1000.0, 1.0, 1.0, 0.0, EqType::Peak)[0];
            assert!((y - x).abs() < 1e-6, "{y} vs {x}");
        }
    }

    fn magnitude(typ: EqType, freq: f64, gain_db: f64, probe: f64) -> f64 {
        let sr = 48000.0;
        let mut eq = Eq::new(sr);
        let mut out = Vec::new();
        for step in 0..48000 {
            let x = (std::f64::consts::TAU * step as f64 * probe / sr).sin();
            let y = eq.process([x, x], freq, db_to_lin(gain_db), 1.0, 0.0, typ);
            if step > 4800 {
                out.push(y[0]);
            }
        }
        (out.iter().map(|s| s * s).sum::<f64>() / out.len() as f64).sqrt()
    }

    #[test]
    fn shelves_boost_their_band_without_touching_the_other() {
        let low = magnitude(EqType::LowShelf, 200.0, 12.0, 50.0);
        let low_high = magnitude(EqType::LowShelf, 200.0, 12.0, 12000.0);
        assert!(low > 1.2, "lowshelf did not boost lows: {low}");
        assert!(low_high < 0.9, "lowshelf altered highs: {low_high}");

        let high = magnitude(EqType::HighShelf, 4000.0, 12.0, 12000.0);
        let high_low = magnitude(EqType::HighShelf, 4000.0, 12.0, 50.0);
        assert!(high > 1.2, "highshelf did not boost highs: {high}");
        assert!(high_low < 0.9, "highshelf altered lows: {high_low}");
    }

    #[test]
    fn zero_gain_shelves_are_unity() {
        for typ in [EqType::LowShelf, EqType::HighShelf] {
            for probe in [50.0, 1000.0, 12000.0] {
                let m = magnitude(typ, 1000.0, 0.0, probe);
                assert!((m - 0.5f64.sqrt()).abs() < 0.02, "{typ:?}: {m}");
            }
        }
    }

    #[test]
    fn shelves_are_finite_across_the_full_q_range() {
        for q in [0.1, 0.5, 1.0, 5.0, 20.0] {
            let mut eq = Eq::new(48000.0);
            for step in 0..2000 {
                let x = (step as f64 * 0.05).sin();
                let y = eq.process([x, x], 500.0, db_to_lin(10.0), q, 0.0, EqType::LowShelf)[0];
                assert!(y.is_finite(), "q={q}: {y}");
            }
        }
    }

    #[test]
    fn clamps_direct_linear_gain_without_nan() {
        let mut eq = Eq::new(48000.0);
        for gain in [0.0, -1.0, f64::NAN, 1e9] {
            for step in 0..500 {
                let x = (step as f64 * 0.05).sin();
                let y = eq.process([x, x], 1000.0, gain, 1.0, 0.0, EqType::Peak)[0];
                assert!(y.is_finite(), "gain={gain}: {y}");
            }
        }
    }
}
