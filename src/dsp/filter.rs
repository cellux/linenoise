//! Zero-delay-feedback (TPT / Cytomic) state-variable filter.

use crate::dsp::{
    collect_params, mod_or_default, pop_frame, saturate_frame, CompileCtx, DspProcessor, DspSpec,
    Frame, InstanceCtx, ModId, ProcessCtx,
};
use crate::error::{Error, Result};

/// Filter topology.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterType {
    Lp12,
    Lp24,
    Hp12,
    Bp12,
    Hp24,
    Bp24,
    Notch,
    Ap12,
}

impl FilterType {
    /// Parse a filter type name.
    pub fn parse(name: &str) -> Option<FilterType> {
        match name {
            "lp12" => Some(FilterType::Lp12),
            "lp24" => Some(FilterType::Lp24),
            "hp12" => Some(FilterType::Hp12),
            "bp12" => Some(FilterType::Bp12),
            "hp24" => Some(FilterType::Hp24),
            "bp24" => Some(FilterType::Bp24),
            "notch" => Some(FilterType::Notch),
            "ap12" => Some(FilterType::Ap12),
            _ => None,
        }
    }
}

/// One TPT-SVF stage's integrator state.
#[derive(Debug, Clone, Copy, Default)]
struct Stage {
    ic1eq: f64,
    ic2eq: f64,
}

impl Stage {
    /// Process one sample, returning `(low, band, high)`.
    fn step(&mut self, x: f64, a1: f64, a2: f64, a3: f64, k: f64) -> (f64, f64, f64) {
        let v3 = x - self.ic2eq;
        let v1 = a1 * self.ic1eq + a2 * v3;
        let v2 = self.ic2eq + a2 * self.ic1eq + a3 * v3;
        self.ic1eq = 2.0 * v1 - self.ic1eq;
        self.ic2eq = 2.0 * v2 - self.ic2eq;
        let low = v2;
        let band = v1;
        let high = x - k * v1 - v2;
        (low, band, high)
    }
}

/// A stereo ZDF state-variable filter.
#[derive(Debug, Clone, Copy)]
pub struct Svf {
    sr: f64,
    left: Stage,
    right: Stage,
    left2: Stage,
    right2: Stage,
    last_fc: f64,
    last_q: f64,
    last_is_24: bool,
    k: f64,
    a1: f64,
    a2: f64,
    a3: f64,
}

impl Svf {
    pub fn new(sr: f64) -> Self {
        Svf {
            sr,
            left: Stage::default(),
            right: Stage::default(),
            left2: Stage::default(),
            right2: Stage::default(),
            last_fc: -1.0,
            last_q: -1.0,
            last_is_24: false,
            k: 0.0,
            a1: 0.0,
            a2: 0.0,
            a3: 0.0,
        }
    }

    /// Process one stereo frame. `fc` must already be clamped to a safe range.
    pub fn process(&mut self, input: Frame, fc: f64, q: f64, drive: f64, typ: FilterType) -> Frame {
        let is_24 = matches!(typ, FilterType::Lp24 | FilterType::Hp24 | FilterType::Bp24);
        if fc != self.last_fc || q != self.last_q || is_24 != self.last_is_24 {
            let g = (std::f64::consts::PI * fc / self.sr).tan();
            let k = if is_24 { 1.0 / q.sqrt() } else { 1.0 / q };
            let (a1, a2, a3) = coefficients(g, k);
            self.last_fc = fc;
            self.last_q = q;
            self.last_is_24 = is_24;
            self.k = k;
            self.a1 = a1;
            self.a2 = a2;
            self.a3 = a3;
        }
        let (k, a1, a2, a3) = (self.k, self.a1, self.a2, self.a3);
        match typ {
            FilterType::Lp24 | FilterType::Hp24 | FilterType::Bp24 => {
                // Two cascaded 12 dB stages; each stage spans `q.sqrt()`.
                let (low1_l, band1_l, high1_l) = self.left.step(input[0], a1, a2, a3, k);
                let (low1_r, band1_r, high1_r) = self.right.step(input[1], a1, a2, a3, k);
                let first = match typ {
                    FilterType::Lp24 => [low1_l, low1_r],
                    FilterType::Hp24 => [high1_l, high1_r],
                    _ => [band1_l, band1_r],
                };
                let sat = saturate_frame(first, drive);
                let (low2_l, band2_l, high2_l) = self.left2.step(sat[0], a1, a2, a3, k);
                let (low2_r, band2_r, high2_r) = self.right2.step(sat[1], a1, a2, a3, k);
                match typ {
                    FilterType::Lp24 => [low2_l, low2_r],
                    FilterType::Hp24 => [high2_l, high2_r],
                    _ => [band2_l, band2_r],
                }
            }
            _ => {
                let (low, band, high) = self.left.step(input[0], a1, a2, a3, k);
                let y_l = match typ {
                    FilterType::Lp12 => low,
                    FilterType::Hp12 => high,
                    FilterType::Bp12 => band,
                    FilterType::Notch => low + high,
                    FilterType::Ap12 => input[0] - 2.0 * k * band,
                    FilterType::Lp24 | FilterType::Hp24 | FilterType::Bp24 => unreachable!(),
                };
                let (low, band, high) = self.right.step(input[1], a1, a2, a3, k);
                let y_r = match typ {
                    FilterType::Lp12 => low,
                    FilterType::Hp12 => high,
                    FilterType::Bp12 => band,
                    FilterType::Notch => low + high,
                    FilterType::Ap12 => input[1] - 2.0 * k * band,
                    FilterType::Lp24 | FilterType::Hp24 | FilterType::Bp24 => unreachable!(),
                };
                saturate_frame([y_l, y_r], drive)
            }
        }
    }
}

fn coefficients(g: f64, k: f64) -> (f64, f64, f64) {
    let a1 = 1.0 / (1.0 + g * (g + k));
    let a2 = g * a1;
    let a3 = g * a2;
    (a1, a2, a3)
}

#[derive(Debug, Clone, Copy)]
struct FilterSpec {
    typ: FilterType,
    freq: ModId,
    q: ModId,
    drive: ModId,
    track: Option<ModId>,
    line: usize,
}

impl DspSpec for FilterSpec {
    fn instantiate(&self, ctx: &InstanceCtx) -> Box<dyn DspProcessor> {
        Box::new(FilterProcessor {
            spec: *self,
            state: Svf::new(ctx.sr),
        })
    }
}

struct FilterProcessor {
    spec: FilterSpec,
    state: Svf,
}

impl DspProcessor for FilterProcessor {
    fn process(&mut self, stack: &mut Vec<Frame>, ctx: &ProcessCtx) -> Result<()> {
        let line = self.spec.line;
        let cutoff = ctx.eval_mod(self.spec.freq, line)?;
        let q = ctx.eval_mod(self.spec.q, line)?.clamp(0.5, 20.0);
        let drive = ctx.eval_mod(self.spec.drive, line)?.clamp(0.0, 1.0);
        let tracked = if let Some(id) = self.spec.track {
            let track = ctx.eval_mod(id, line)?;
            if track != 0.0 {
                cutoff * 2f64.powf(((ctx.voice_pitch(line)? - 60.0) / 12.0) * track)
            } else {
                cutoff
            }
        } else {
            cutoff
        };
        let hi = 0.45 * ctx.sample_rate();
        let fc = tracked.clamp(20.0_f64.min(hi), hi);
        let input = pop_frame(stack, line)?;
        stack.push(self.state.process(input, fc, q, drive, self.spec.typ));
        Ok(())
    }
}

pub fn compile(
    params: &[(String, String)],
    line: usize,
    ctx: &mut dyn CompileCtx,
) -> Result<Box<dyn DspSpec>> {
    let map = collect_params(params, &["type", "freq", "q", "drive", "track"], line)?;
    ctx.require_stack(1, line, "filter")?;
    let typ = match map.get("type") {
        Some(value) => {
            let expanded = ctx.expand_plain(value, line)?;
            FilterType::parse(&expanded)
                .ok_or_else(|| Error::at(line, format!("unknown filter type '{}'", expanded)))?
        }
        None => FilterType::Lp24,
    };
    let freq = mod_or_default(ctx, &map, "freq", 2000.0, line, false)?;
    let q = mod_or_default(ctx, &map, "q", std::f64::consts::FRAC_1_SQRT_2, line, false)?;
    let drive = mod_or_default(ctx, &map, "drive", 0.0, line, false)?;
    let track = match map.get("track") {
        Some(value) => {
            if ctx.in_post() {
                return Err(Error::at(line, "filter track is not allowed after bus"));
            }
            Some(ctx.mod_signal(value, line, false)?)
        }
        None => None,
    };
    Ok(Box::new(FilterSpec {
        typ,
        freq,
        q,
        drive,
        track,
        line,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rms(samples: &[f64]) -> f64 {
        (samples.iter().map(|s| s * s).sum::<f64>() / samples.len() as f64).sqrt()
    }

    fn response(typ: FilterType, cutoff: f64, q: f64, freq: f64) -> f64 {
        let sr = 48000.0;
        let mut filter = Svf::new(sr);
        let mut out = Vec::new();
        for step in 0..4800 {
            let x = (std::f64::consts::TAU * step as f64 * freq / sr).sin();
            let y = filter.process([x, x], cutoff, q, 0.0, typ);
            if step > 500 {
                out.push(y[0]);
            }
        }
        rms(&out)
    }

    #[test]
    fn lowpass_attenuates_and_passes() {
        let pass = response(
            FilterType::Lp24,
            2000.0,
            std::f64::consts::FRAC_1_SQRT_2,
            200.0,
        );
        let stop = response(
            FilterType::Lp24,
            2000.0,
            std::f64::consts::FRAC_1_SQRT_2,
            12000.0,
        );
        assert!(pass > 0.5, "passband too quiet: {pass}");
        assert!(
            stop < pass * 0.2,
            "stopband not attenuated: {stop} vs {pass}"
        );
    }

    #[test]
    fn highpass_and_bandpass_behave() {
        let low_stop = response(
            FilterType::Hp12,
            2000.0,
            std::f64::consts::FRAC_1_SQRT_2,
            100.0,
        );
        let high_pass = response(
            FilterType::Hp12,
            2000.0,
            std::f64::consts::FRAC_1_SQRT_2,
            10000.0,
        );
        assert!(high_pass > low_stop);
        let band_pass = response(FilterType::Bp12, 2000.0, 5.0, 2000.0);
        let band_stop = response(FilterType::Bp12, 2000.0, 5.0, 200.0);
        assert!(band_pass > band_stop);
    }

    #[test]
    fn resonance_boosts_without_blowing_up() {
        let quiet = response(
            FilterType::Lp24,
            1000.0,
            std::f64::consts::FRAC_1_SQRT_2,
            1000.0,
        );
        let resonant = response(FilterType::Lp24, 1000.0, 10.0, 1000.0);
        assert!(resonant > quiet);
        assert!(resonant < 20.0, "unexpected blowup: {resonant}");
    }

    #[test]
    fn notch_rejects_the_cutoff_and_passes_elsewhere() {
        let stop = response(FilterType::Notch, 2000.0, 2.0, 2000.0);
        let low = response(FilterType::Notch, 2000.0, 2.0, 100.0);
        let high = response(FilterType::Notch, 2000.0, 2.0, 15000.0);
        assert!(stop < low, "notch did not reject: {stop} vs {low}");
        assert!(stop < high, "notch did not reject: {stop} vs {high}");
    }

    #[test]
    fn cascaded_filters_roll_off_more_steeply() {
        let hp12 = response(FilterType::Hp12, 2000.0, 2.0, 500.0);
        let hp24 = response(FilterType::Hp24, 2000.0, 2.0, 500.0);
        assert!(hp24 < hp12, "hp24 not steeper: {hp24} vs {hp12}");
        let bp12 = response(FilterType::Bp12, 2000.0, 2.0, 500.0);
        let bp24 = response(FilterType::Bp24, 2000.0, 2.0, 500.0);
        assert!(bp24 < bp12, "bp24 not steeper: {bp24} vs {bp12}");
    }

    #[test]
    fn allpass_preserves_rms_while_shifting_phase() {
        let sr = 48000.0;
        let freq = 2000.0;
        let amp = 0.5;
        let mut filter = Svf::new(sr);
        let mut out = Vec::new();
        for step in 0..4800 {
            let x = amp * (std::f64::consts::TAU * step as f64 * freq / sr).sin();
            out.push(filter.process([x, x], 2000.0, 1.0, 0.0, FilterType::Ap12)[0]);
        }
        let out_rms = rms(&out[500..]);
        assert!((out_rms - amp / std::f64::consts::SQRT_2).abs() < 0.02);
    }

    #[test]
    fn drive_is_continuous_at_zero() {
        let sr = 48000.0;
        let input: Vec<f64> = (0..500)
            .map(|step| (std::f64::consts::TAU * step as f64 * 300.0 / sr).sin())
            .collect();
        let mut bypass = Svf::new(sr);
        let mut driven = Svf::new(sr);
        for (index, &x) in input.iter().enumerate() {
            let a = bypass.process(
                [x, x],
                2000.0,
                std::f64::consts::FRAC_1_SQRT_2,
                0.0,
                FilterType::Lp12,
            )[0];
            let b = driven.process(
                [x, x],
                2000.0,
                std::f64::consts::FRAC_1_SQRT_2,
                1e-9,
                FilterType::Lp12,
            )[0];
            assert!((a - b).abs() < 1e-6, "sample {index}: {a} vs {b}");
        }
    }
}
