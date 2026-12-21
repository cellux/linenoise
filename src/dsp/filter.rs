//! Zero-delay-feedback (TPT / Cytomic) state-variable filter.

use crate::dsp::{
    collect_params, mod_or_default, pop_frame, BlockCtx, CompileCtx, DspProcessor, DspSpec, Frame,
    InstanceCtx, ModId, ProcessCtx, BLOCK_SIZE,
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
    #[inline(always)]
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
    stereo_diverged: bool,
    last_fc: f64,
    last_q: f64,
    last_is_24: bool,
    k: f64,
    a1: f64,
    a2: f64,
    a3: f64,
    last_drive: f64,
    sat_a: f64,
    sat_inv_tanh: f64,
}

impl Svf {
    pub fn new(sr: f64) -> Self {
        Svf {
            sr,
            left: Stage::default(),
            right: Stage::default(),
            left2: Stage::default(),
            right2: Stage::default(),
            stereo_diverged: false,
            last_fc: -1.0,
            last_q: -1.0,
            last_is_24: false,
            k: 0.0,
            a1: 0.0,
            a2: 0.0,
            a3: 0.0,
            last_drive: 0.0,
            sat_a: 0.0,
            sat_inv_tanh: 0.0,
        }
    }

    #[inline(always)]
    fn saturate_sample(&self, x: f64) -> f64 {
        if self.sat_a < 1e-6 {
            x
        } else {
            (self.sat_a * x).tanh() * self.sat_inv_tanh
        }
    }

    /// Process one stereo frame. `fc` must already be clamped to a safe range.
    #[inline]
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
        if drive != self.last_drive {
            let a = 8.0 * drive;
            self.last_drive = drive;
            self.sat_a = a;
            self.sat_inv_tanh = if a < 1e-6 { 0.0 } else { 1.0 / a.tanh() };
        }
        let (k, a1, a2, a3) = (self.k, self.a1, self.a2, self.a3);

        // Bit-exact mono fast path: while both channels remain identical,
        // advance only the left integrator stages and mirror the output.
        if !self.stereo_diverged {
            if input[0] == input[1] {
                let y = match typ {
                    FilterType::Lp24 | FilterType::Hp24 | FilterType::Bp24 => {
                        let (low1, band1, high1) = self.left.step(input[0], a1, a2, a3, k);
                        let first = match typ {
                            FilterType::Lp24 => low1,
                            FilterType::Hp24 => high1,
                            _ => band1,
                        };
                        let sat = self.saturate_sample(first);
                        let (low2, band2, high2) = self.left2.step(sat, a1, a2, a3, k);
                        match typ {
                            FilterType::Lp24 => low2,
                            FilterType::Hp24 => high2,
                            _ => band2,
                        }
                    }
                    _ => {
                        let (low, band, high) = self.left.step(input[0], a1, a2, a3, k);
                        let y = match typ {
                            FilterType::Lp12 => low,
                            FilterType::Hp12 => high,
                            FilterType::Bp12 => band,
                            FilterType::Notch => low + high,
                            FilterType::Ap12 => input[0] - 2.0 * k * band,
                            FilterType::Lp24 | FilterType::Hp24 | FilterType::Bp24 => {
                                unreachable!()
                            }
                        };
                        self.saturate_sample(y)
                    }
                };
                return [y, y];
            }
            self.right = self.left;
            self.right2 = self.left2;
            self.stereo_diverged = true;
        }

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
                let sat = [
                    self.saturate_sample(first[0]),
                    self.saturate_sample(first[1]),
                ];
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
                [self.saturate_sample(y_l), self.saturate_sample(y_r)]
            }
        }
    }

    /// Update cached filter and saturation coefficients for `(fc, q, drive, typ)`.
    #[inline(always)]
    fn update_coeffs(&mut self, fc: f64, q: f64, drive: f64, typ: FilterType) {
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
        if drive != self.last_drive {
            let a = 8.0 * drive;
            self.last_drive = drive;
            self.sat_a = a;
            self.sat_inv_tanh = if a < 1e-6 { 0.0 } else { 1.0 / a.tanh() };
        }
    }

    /// Process a contiguous block with fixed `(fc, q, drive, typ)`, hoisting
    /// coefficient setup, mono/stereo selection, and topology dispatch out of
    /// the inner sample loop.
    #[inline]
    pub fn process_static_block(
        &mut self,
        buf: &mut [Frame],
        fc: f64,
        q: f64,
        drive: f64,
        typ: FilterType,
    ) {
        self.update_coeffs(fc, q, drive, typ);
        let (k, a1, a2, a3) = (self.k, self.a1, self.a2, self.a3);
        let sat_a = self.sat_a;
        let sat_inv = self.sat_inv_tanh;
        let has_sat = sat_a >= 1e-6;

        let all_mono = !self.stereo_diverged && buf.iter().all(|f| f[0] == f[1]);
        if all_mono {
            match (typ, has_sat) {
                (FilterType::Lp12, false) => {
                    for frame in buf {
                        let (low, _, _) = self.left.step(frame[0], a1, a2, a3, k);
                        *frame = [low, low];
                    }
                }
                (FilterType::Hp12, false) => {
                    for frame in buf {
                        let (_, _, high) = self.left.step(frame[0], a1, a2, a3, k);
                        *frame = [high, high];
                    }
                }
                (FilterType::Bp12, false) => {
                    for frame in buf {
                        let (_, band, _) = self.left.step(frame[0], a1, a2, a3, k);
                        *frame = [band, band];
                    }
                }
                (FilterType::Lp24, false) => {
                    for frame in buf {
                        let (low1, _, _) = self.left.step(frame[0], a1, a2, a3, k);
                        let (low2, _, _) = self.left2.step(low1, a1, a2, a3, k);
                        *frame = [low2, low2];
                    }
                }
                (FilterType::Lp24, true) => {
                    for frame in buf {
                        let (low1, _, _) = self.left.step(frame[0], a1, a2, a3, k);
                        let sat = (sat_a * low1).tanh() * sat_inv;
                        let (low2, _, _) = self.left2.step(sat, a1, a2, a3, k);
                        *frame = [low2, low2];
                    }
                }
                _ => {
                    for frame in buf {
                        *frame = self.process(*frame, fc, q, drive, typ);
                    }
                }
            }
            return;
        }
        for frame in buf {
            *frame = self.process(*frame, fc, q, drive, typ);
        }
    }

    /// Process a contiguous block with per-sample cutoffs and fixed
    /// `(q, drive, typ)`.
    #[allow(clippy::too_many_arguments)]
    #[inline]
    pub fn process_modulated_block(
        &mut self,
        buf: &mut [Frame],
        cutoffs: &[f64],
        track_mul: f64,
        lo: f64,
        hi: f64,
        q: f64,
        drive: f64,
        typ: FilterType,
    ) {
        let is_24 = matches!(typ, FilterType::Lp24 | FilterType::Hp24 | FilterType::Bp24);
        let k = if is_24 { 1.0 / q.sqrt() } else { 1.0 / q };
        if drive != self.last_drive {
            let a = 8.0 * drive;
            self.last_drive = drive;
            self.sat_a = a;
            self.sat_inv_tanh = if a < 1e-6 { 0.0 } else { 1.0 / a.tanh() };
        }
        let sat_a = self.sat_a;
        let sat_inv = self.sat_inv_tanh;
        let has_sat = sat_a >= 1e-6;
        let pi_inv_sr = std::f64::consts::PI / self.sr;

        let all_mono = !self.stereo_diverged && buf.iter().all(|f| f[0] == f[1]);
        if all_mono && typ == FilterType::Lp24 {
            let mut last_fc = self.last_fc;
            let mut a1 = self.a1;
            let mut a2 = self.a2;
            let mut a3 = self.a3;
            if q != self.last_q || !self.last_is_24 {
                last_fc = -1.0;
            }
            if has_sat {
                for (frame, &cutoff) in buf.iter_mut().zip(cutoffs) {
                    let fc = (cutoff * track_mul).clamp(lo, hi);
                    if fc != last_fc {
                        let g = (pi_inv_sr * fc).tan();
                        (a1, a2, a3) = coefficients(g, k);
                        last_fc = fc;
                    }
                    let (low1, _, _) = self.left.step(frame[0], a1, a2, a3, k);
                    let sat = (sat_a * low1).tanh() * sat_inv;
                    let (low2, _, _) = self.left2.step(sat, a1, a2, a3, k);
                    *frame = [low2, low2];
                }
            } else {
                for (frame, &cutoff) in buf.iter_mut().zip(cutoffs) {
                    let fc = (cutoff * track_mul).clamp(lo, hi);
                    if fc != last_fc {
                        let g = (pi_inv_sr * fc).tan();
                        (a1, a2, a3) = coefficients(g, k);
                        last_fc = fc;
                    }
                    let (low1, _, _) = self.left.step(frame[0], a1, a2, a3, k);
                    let (low2, _, _) = self.left2.step(low1, a1, a2, a3, k);
                    *frame = [low2, low2];
                }
            }
            self.last_fc = last_fc;
            self.last_q = q;
            self.last_is_24 = true;
            self.k = k;
            self.a1 = a1;
            self.a2 = a2;
            self.a3 = a3;
            return;
        }
        for (frame, &cutoff) in buf.iter_mut().zip(cutoffs) {
            let fc = (cutoff * track_mul).clamp(lo, hi);
            *frame = self.process(*frame, fc, q, drive, typ);
        }
    }
}

#[inline(always)]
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
            last_track_exp: f64::NAN,
            cached_track_mul: 1.0,
        })
    }
}

struct FilterProcessor {
    spec: FilterSpec,
    state: Svf,
    last_track_exp: f64,
    cached_track_mul: f64,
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
                let exp = ((ctx.voice_pitch(line)? - 60.0) / 12.0) * track;
                if exp != self.last_track_exp {
                    self.last_track_exp = exp;
                    self.cached_track_mul = 2f64.powf(exp);
                }
                cutoff * self.cached_track_mul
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

    fn process_block(
        &mut self,
        stack: &mut Vec<[Frame; BLOCK_SIZE]>,
        ctx: &BlockCtx,
        _need: usize,
        _produces: usize,
        line: usize,
    ) -> Result<()> {
        let buf = stack
            .last_mut()
            .ok_or_else(|| Error::at(line, "stack underflow"))?;
        let len = ctx.len();
        let hi = 0.45 * ctx.sample_rate();
        let lo = 20.0_f64.min(hi);

        let static_q = ctx.const_mod(self.spec.q).map(|v| v.clamp(0.5, 20.0));
        let static_drive = ctx.const_mod(self.spec.drive).map(|v| v.clamp(0.0, 1.0));
        let static_track_mul = match self.spec.track {
            None => Some(1.0),
            Some(id) => match (ctx.const_mod(id), ctx.const_voice_pitch()) {
                (Some(0.0), _) => Some(1.0),
                (Some(track), Some(vp)) => {
                    let exp = ((vp - 60.0) / 12.0) * track;
                    if exp != self.last_track_exp {
                        self.last_track_exp = exp;
                        self.cached_track_mul = 2f64.powf(exp);
                    }
                    Some(self.cached_track_mul)
                }
                _ => None,
            },
        };

        // Fast path: constant q, drive, and key-tracking (static or modulated cutoff).
        if let (Some(q), Some(drive), Some(track_mul)) = (static_q, static_drive, static_track_mul)
        {
            if let Some(cutoff) = ctx.const_mod(self.spec.freq) {
                let fc = (cutoff * track_mul).clamp(lo, hi);
                self.state
                    .process_static_block(&mut buf[..len], fc, q, drive, self.spec.typ);
                return Ok(());
            }
            let mut freq_buf = [0.0f64; BLOCK_SIZE];
            ctx.eval_mod_block(self.spec.freq, line, &mut freq_buf)?;
            self.state.process_modulated_block(
                &mut buf[..len],
                &freq_buf[..len],
                track_mul,
                lo,
                hi,
                q,
                drive,
                self.spec.typ,
            );
            return Ok(());
        }

        // General block path: batch-evaluate all dynamic tracks.
        let mut freq_buf = [0.0f64; BLOCK_SIZE];
        ctx.eval_mod_block(self.spec.freq, line, &mut freq_buf)?;
        let mut q_buf = [0.0f64; BLOCK_SIZE];
        if static_q.is_none() {
            ctx.eval_mod_block(self.spec.q, line, &mut q_buf)?;
        }
        let mut drive_buf = [0.0f64; BLOCK_SIZE];
        if static_drive.is_none() {
            ctx.eval_mod_block(self.spec.drive, line, &mut drive_buf)?;
        }
        let mut track_buf = [0.0f64; BLOCK_SIZE];
        let mut vp_buf = [0.0f64; BLOCK_SIZE];
        if let Some(id) = self.spec.track {
            ctx.eval_mod_block(id, line, &mut track_buf)?;
            if track_buf[..len].iter().any(|&t| t != 0.0) {
                ctx.voice_pitch_block(line, &mut vp_buf)?;
            }
        }
        for i in 0..len {
            let q = static_q.unwrap_or_else(|| q_buf[i].clamp(0.5, 20.0));
            let drive = static_drive.unwrap_or_else(|| drive_buf[i].clamp(0.0, 1.0));
            let cutoff = freq_buf[i];
            let tracked = if self.spec.track.is_some() && track_buf[i] != 0.0 {
                let exp = ((vp_buf[i] - 60.0) / 12.0) * track_buf[i];
                if exp != self.last_track_exp {
                    self.last_track_exp = exp;
                    self.cached_track_mul = 2f64.powf(exp);
                }
                cutoff * self.cached_track_mul
            } else {
                cutoff
            };
            let fc = tracked.clamp(lo, hi);
            buf[i] = self.state.process(buf[i], fc, q, drive, self.spec.typ);
        }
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
