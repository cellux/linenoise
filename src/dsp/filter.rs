//! Zero-delay-feedback (TPT / Cytomic) state-variable filter.

use crate::dsp::{saturate_frame, Frame};

/// Filter topology.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterType {
    Lp12,
    Lp24,
    Hp12,
    Bp12,
}

impl FilterType {
    /// Parse a filter type name.
    pub fn parse(name: &str) -> Option<FilterType> {
        match name {
            "lp12" => Some(FilterType::Lp12),
            "lp24" => Some(FilterType::Lp24),
            "hp12" => Some(FilterType::Hp12),
            "bp12" => Some(FilterType::Bp12),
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
    last_lp24: bool,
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
            last_lp24: false,
            k: 0.0,
            a1: 0.0,
            a2: 0.0,
            a3: 0.0,
        }
    }

    /// Process one stereo frame. `fc` must already be clamped to a safe range.
    pub fn process(&mut self, input: Frame, fc: f64, q: f64, drive: f64, typ: FilterType) -> Frame {
        let is_lp24 = typ == FilterType::Lp24;
        if fc != self.last_fc || q != self.last_q || is_lp24 != self.last_lp24 {
            let g = (std::f64::consts::PI * fc / self.sr).tan();
            let k = if is_lp24 { 1.0 / q.sqrt() } else { 1.0 / q };
            let (a1, a2, a3) = coefficients(g, k);
            self.last_fc = fc;
            self.last_q = q;
            self.last_lp24 = is_lp24;
            self.k = k;
            self.a1 = a1;
            self.a2 = a2;
            self.a3 = a3;
        }
        let (k, a1, a2, a3) = (self.k, self.a1, self.a2, self.a3);
        match typ {
            FilterType::Lp24 => {
                // Two cascaded low-pass stages; each stage spans `q.sqrt()`.
                let (low1_l, _, _) = self.left.step(input[0], a1, a2, a3, k);
                let (low1_r, _, _) = self.right.step(input[1], a1, a2, a3, k);
                let sat = saturate_frame([low1_l, low1_r], drive);
                let (low2_l, _, _) = self.left2.step(sat[0], a1, a2, a3, k);
                let (low2_r, _, _) = self.right2.step(sat[1], a1, a2, a3, k);
                [low2_l, low2_r]
            }
            _ => {
                let (low, band, high) = self.left.step(input[0], a1, a2, a3, k);
                let y_l = match typ {
                    FilterType::Lp12 => low,
                    FilterType::Hp12 => high,
                    FilterType::Bp12 => band,
                    FilterType::Lp24 => unreachable!(),
                };
                let (low, band, high) = self.right.step(input[1], a1, a2, a3, k);
                let y_r = match typ {
                    FilterType::Lp12 => low,
                    FilterType::Hp12 => high,
                    FilterType::Bp12 => band,
                    FilterType::Lp24 => unreachable!(),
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

#[cfg(test)]
mod tests {
    use super::*;

    fn rms(samples: &[f64]) -> f64 {
        (samples.iter().map(|s| s * s).sum::<f64>() / samples.len() as f64).sqrt()
    }

    /// Feed a sine at `freq` and return the output RMS of the left channel.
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
        // A resonant lowpass at its cutoff exceeds unity but stays finite.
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
