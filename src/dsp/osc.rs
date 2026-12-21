//! Band-limited oscillator with split detune, thru-zero FM, hard sync, PWM,
//! and deterministic noise.

use crate::dsp::{
    collect_params, mod_or_default, pop_frame, CompileCtx, DspProcessor, DspSpec, EnvEffect, Frame,
    InstanceCtx, ModId, ProcessCtx,
};
use crate::error::{Error, Result};
use crate::params::midi_to_freq;
use crate::util::{hash_unit, seed64, splitmix64, wrap_unit};

/// Oscillator waveform.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OscWave {
    Sine,
    Tri,
    Saw,
    Pulse,
    Noise,
    Pink,
    Brown,
}

impl OscWave {
    /// Parse a waveform name.
    pub fn parse(name: &str) -> Option<OscWave> {
        match name {
            "sine" => Some(OscWave::Sine),
            "tri" => Some(OscWave::Tri),
            "saw" => Some(OscWave::Saw),
            "pulse" => Some(OscWave::Pulse),
            "noise" => Some(OscWave::Noise),
            "pink" => Some(OscWave::Pink),
            "brown" => Some(OscWave::Brown),
            _ => None,
        }
    }
}

/// A 2-tap PolyBLEP step residual for normalized phase `t` and step size
/// `dt = freq / sr`.
fn poly_blep(t: f64, dt: f64) -> f64 {
    if dt <= 0.0 || dt >= 0.5 {
        return 0.0;
    }
    if t < dt {
        let x = t / dt;
        x + x - x * x - 1.0
    } else if t > 1.0 - dt {
        let x = (t - 1.0) / dt;
        x * x + x + x + 1.0
    } else {
        0.0
    }
}

/// A 2-tap PolyBLAMP slope-discontinuity residual for normalized phase `t`.
fn poly_blamp(t: f64, dt: f64) -> f64 {
    if dt <= 0.0 || dt >= 0.5 {
        return 0.0;
    }
    if t < dt {
        let x = t / dt;
        -1.0 / 3.0 * (x - 1.0).powi(3)
    } else if t > 1.0 - dt {
        let x = (t - 1.0) / dt;
        1.0 / 3.0 * (x + 1.0).powi(3)
    } else {
        0.0
    }
}

/// One bipolar triangle cycle.
fn naive_tri(p: f64) -> f64 {
    if p < 0.25 {
        4.0 * p
    } else if p < 0.75 {
        2.0 - 4.0 * p
    } else {
        4.0 * p - 4.0
    }
}

/// Split-detuned, optionally FM/sync-modulated oscillator.
#[derive(Debug, Clone)]
pub struct Osc {
    wave: OscWave,
    sr: f64,
    phase_hi: f64,
    phase_lo: f64,
    master: f64,
    rng: u64,
    seed: u64,
    pink: [f64; 7],
    brown: f64,
}

impl Osc {
    /// Create an oscillator with initial phase in cycles and a PRNG seed state.
    pub fn new(wave: OscWave, sr: f64, initial_phase: f64, seed: u64) -> Self {
        let phase = wrap_unit(initial_phase);
        Osc {
            wave,
            sr,
            phase_hi: phase,
            phase_lo: phase,
            master: 0.0,
            rng: seed,
            seed,
            pink: [0.0; 7],
            brown: 0.0,
        }
    }

    fn noise_sample(&mut self) -> f64 {
        self.rng = splitmix64(self.rng);
        let unit = (self.rng >> 11) as f64 / (1u64 << 53) as f64;
        unit * 2.0 - 1.0
    }

    /// Paul Kellet's 7-stage pinking filter.
    fn pink_sample(&mut self) -> f64 {
        let w = self.noise_sample();
        self.pink[0] = 0.99886 * self.pink[0] + w * 0.0555179;
        self.pink[1] = 0.99332 * self.pink[1] + w * 0.0750759;
        self.pink[2] = 0.96900 * self.pink[2] + w * 0.1538520;
        self.pink[3] = 0.86650 * self.pink[3] + w * 0.3104856;
        self.pink[4] = 0.55000 * self.pink[4] + w * 0.5329522;
        self.pink[5] = -0.7616 * self.pink[5] - w * 0.0168980;
        let sum = self.pink[0]
            + self.pink[1]
            + self.pink[2]
            + self.pink[3]
            + self.pink[4]
            + self.pink[5]
            + self.pink[6]
            + w * 0.5362;
        self.pink[6] = w * 0.115926;
        (sum * 0.11).clamp(-1.0, 1.0)
    }

    /// Leaky-integrated brown noise.
    fn brown_sample(&mut self) -> f64 {
        let w = self.noise_sample();
        self.brown = (self.brown + 0.02 * w) * 0.998;
        (self.brown * 3.5).clamp(-1.0, 1.0)
    }

    /// Render one sample.
    ///
    /// `freq` is the base frequency in Hz, `detune` the split-detune spread in
    /// semitones, `pw` the pulse width, `fm` the phase-modulation index and
    /// `mod_mono` the (already downmixed) modulator sample. `sync_freq` drives
    /// the hard-sync master ramp when `sync` is true.
    #[allow(clippy::too_many_arguments)]
    pub fn process(
        &mut self,
        freq: f64,
        detune: f64,
        pw: f64,
        fm: f64,
        mod_mono: f64,
        sync: bool,
        sync_freq: f64,
    ) -> f64 {
        if matches!(self.wave, OscWave::Noise | OscWave::Pink | OscWave::Brown) {
            if sync {
                let dt_master = sync_freq / self.sr;
                self.master += dt_master;
                if self.master >= 1.0 {
                    self.master = wrap_unit(self.master);
                    self.rng = self.seed;
                    self.pink = [0.0; 7];
                    self.brown = 0.0;
                }
            }
            return match self.wave {
                OscWave::Pink => self.pink_sample(),
                OscWave::Brown => self.brown_sample(),
                _ => self.noise_sample(),
            };
        }

        let (dt_hi, dt_lo) = if detune == 0.0 {
            let dt = freq / self.sr;
            (dt, dt)
        } else {
            let ratio = 2f64.powf(detune / 24.0);
            (freq * ratio / self.sr, freq / ratio / self.sr)
        };

        // Sample the current phase first (so a fresh voice starts at the
        // configured initial phase), then advance and wrap into `[0, 1)`.
        let fm_offset = fm * mod_mono;
        let out = if detune == 0.0 && self.phase_hi == self.phase_lo {
            let p = wrap_unit(self.phase_hi + fm_offset);
            let value = self.wave_value(p, dt_hi, pw);
            let next = wrap_unit(self.phase_hi + dt_hi);
            self.phase_hi = next;
            self.phase_lo = next;
            value
        } else {
            let p_hi = wrap_unit(self.phase_hi + fm_offset);
            let p_lo = wrap_unit(self.phase_lo + fm_offset);
            let value = 0.5 * (self.wave_value(p_hi, dt_hi, pw) + self.wave_value(p_lo, dt_lo, pw));
            self.phase_hi = wrap_unit(self.phase_hi + dt_hi);
            self.phase_lo = wrap_unit(self.phase_lo + dt_lo);
            value
        };

        if sync {
            let dt_master = sync_freq / self.sr;
            self.master += dt_master;
            if self.master >= 1.0 {
                let wrapped = wrap_unit(self.master);
                let frac = if dt_master > 0.0 {
                    wrapped / dt_master
                } else {
                    0.0
                };
                self.master = wrapped;
                self.phase_hi = wrap_unit(frac * dt_hi);
                self.phase_lo = wrap_unit(frac * dt_lo);
            }
        }
        out
    }

    fn wave_value(&self, p: f64, dt: f64, pw: f64) -> f64 {
        match self.wave {
            OscWave::Sine => (std::f64::consts::TAU * p).sin(),
            OscWave::Saw => 2.0 * p - 1.0 - poly_blep(p, dt),
            OscWave::Pulse => {
                // Clamp pulse width per sub-oscillator whenever PolyBLEP is
                // active (`0 < dt < 0.5`) so the two step residuals never
                // overlap and overshoot `[-1, 1]`.
                let pw_eff = if dt > 0.0 && dt < 0.5 {
                    pw.clamp(dt.max(0.01), (1.0 - dt).min(0.99))
                } else {
                    pw.clamp(0.01, 0.99)
                };
                let base = if p < pw_eff { 1.0 } else { -1.0 };
                base + poly_blep(p, dt) - poly_blep(wrap_unit(p - pw_eff), dt)
            }
            OscWave::Tri => {
                // `poly_blamp` is positive near each corner: subtract at the
                // +1 peak (`p = 0.25`, slope change `-8`) and add at the -1
                // trough (`p = 0.75`, slope change `+8`) to round both corners.
                let slope_change = 8.0 * dt;
                let value = naive_tri(p) - poly_blamp(wrap_unit(p - 0.25), dt) * slope_change
                    + poly_blamp(wrap_unit(p - 0.75), dt) * slope_change;
                value.clamp(-1.0, 1.0)
            }
            OscWave::Noise | OscWave::Pink | OscWave::Brown => {
                unreachable!("noise is handled before wave_value")
            }
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct OscSpec {
    wave: OscWave,
    /// Voice pitch in MIDI, or `None` when `freq` supplies Hz directly.
    pitch: Option<ModId>,
    /// Direct frequency in Hz, bypassing `midi_to_freq`.
    freq: Option<ModId>,
    pw: ModId,
    detune: ModId,
    phase: f64,
    free: bool,
    sync: ModId,
    /// Hard-sync master pitch in MIDI, or `None` when `sync.freq` is used.
    sync_pitch: Option<ModId>,
    /// Hard-sync master frequency in Hz.
    sync_freq: Option<ModId>,
    seed: i64,
    fm: Option<ModId>,
    amp: Option<ModId>,
    node_index: u64,
    line: usize,
}

impl DspSpec for OscSpec {
    fn stack_effect(&self) -> (i64, i64) {
        if self.fm.is_some() {
            (1, 0)
        } else {
            (0, 1)
        }
    }

    fn env_effect(&self) -> EnvEffect {
        if self.fm.is_some() {
            EnvEffect::ReplaceEmpty
        } else {
            EnvEffect::PushEmpty
        }
    }

    fn lifetime_mod(&self) -> Option<ModId> {
        self.amp
    }

    fn instantiate(&self, ctx: &InstanceCtx) -> Box<dyn DspProcessor> {
        let initial = if self.free {
            hash_unit(
                self.seed,
                ctx.voice_index,
                ctx.unison_index,
                self.node_index,
            )
        } else {
            self.phase
        };
        // Unison sub-voice phase offsets every oscillator in the voice.
        let initial = (initial + ctx.phase_offset).rem_euclid(1.0);
        let state = Osc::new(
            self.wave,
            ctx.sr,
            initial,
            seed64(
                self.seed,
                ctx.voice_index,
                ctx.unison_index,
                self.node_index,
            ),
        );
        Box::new(OscProcessor { spec: *self, state })
    }
}

struct OscProcessor {
    spec: OscSpec,
    state: Osc,
}

impl DspProcessor for OscProcessor {
    fn process(&mut self, stack: &mut Vec<Frame>, ctx: &ProcessCtx) -> Result<()> {
        let line = self.spec.line;
        let mod_mono = match self.spec.fm {
            Some(_) => {
                let modulator = pop_frame(stack, line)?;
                0.5 * (modulator[0] + modulator[1])
            }
            None => 0.0,
        };
        let freq = match self.spec.freq {
            Some(id) => ctx.eval_mod(id, line)?.max(0.0),
            None => {
                let pitch = ctx.eval_mod(self.spec.pitch.expect("pitch or freq"), line)?;
                midi_to_freq(pitch.clamp(0.0, 127.0))
            }
        };
        let pw = ctx.eval_mod(self.spec.pw, line)?.clamp(0.01, 0.99);
        let detune = ctx.eval_mod(self.spec.detune, line)?.max(0.0);
        let fm_index = match self.spec.fm {
            Some(id) => ctx.eval_mod(id, line)?,
            None => 0.0,
        };
        let sync = ctx.eval_mod(self.spec.sync, line)? != 0.0;
        let sync_freq = if sync {
            match self.spec.sync_freq {
                Some(id) => ctx.eval_mod(id, line)?.max(0.0),
                None => {
                    let sync_pitch =
                        ctx.eval_mod(self.spec.sync_pitch.expect("sync.pitch or sync.freq"), line)?;
                    midi_to_freq(sync_pitch.clamp(0.0, 127.0))
                }
            }
        } else {
            0.0
        };
        let amp = match self.spec.amp {
            Some(id) => ctx.eval_mod(id, line)?,
            None => 1.0,
        };
        let value = self
            .state
            .process(freq, detune, pw, fm_index, mod_mono, sync, sync_freq)
            * amp;
        stack.push([value, value]);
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
        &[
            "wave",
            "pitch",
            "freq",
            "pw",
            "detune",
            "phase",
            "fm",
            "sync",
            "sync.pitch",
            "sync.freq",
            "seed",
            "amp",
        ],
        line,
    )?;
    let has_fm = map.contains_key("fm");
    if has_fm {
        ctx.require_stack(1, line, "osc")?;
    }
    let wave = match map.get("wave") {
        Some(value) => {
            let expanded = ctx.expand_plain(value, line)?;
            OscWave::parse(&expanded)
                .ok_or_else(|| Error::at(line, format!("unknown oscillator wave '{}'", expanded)))?
        }
        None => OscWave::Sine,
    };
    if map.contains_key("freq") && map.contains_key("pitch") {
        return Err(Error::at(
            line,
            "osc cannot specify both 'pitch' and 'freq'",
        ));
    }
    if map.contains_key("sync.freq") && map.contains_key("sync.pitch") {
        return Err(Error::at(
            line,
            "osc cannot specify both 'sync.pitch' and 'sync.freq'",
        ));
    }
    let freq = match map.get("freq") {
        Some(value) => Some(ctx.mod_signal(value, line, false)?),
        None => None,
    };
    let pitch = match map.get("pitch") {
        Some(value) => Some(ctx.mod_signal(value, line, true)?),
        None if freq.is_some() => None,
        None if ctx.in_post() => {
            return Err(Error::at(
                line,
                "osc pitch is required after bus (or use freq)",
            ));
        }
        None => Some(ctx.default_voice_pitch(line)?),
    };
    let pw = mod_or_default(ctx, &map, "pw", 0.5, line, false)?;
    let detune = mod_or_default(ctx, &map, "detune", 0.0, line, false)?;
    let (phase, free) = match map.get("phase") {
        Some(value) => {
            let expanded = ctx.expand_plain(value, line)?;
            if expanded == "free" {
                (0.0, true)
            } else {
                (ctx.parse_scalar(&expanded, line)?.rem_euclid(1.0), false)
            }
        }
        None => (0.0, false),
    };
    let has_sync = map.contains_key("sync");
    let sync = mod_or_default(ctx, &map, "sync", 0.0, line, false)?;
    let sync_freq = match map.get("sync.freq") {
        Some(value) => Some(ctx.mod_signal(value, line, false)?),
        None => None,
    };
    let sync_pitch = match map.get("sync.pitch") {
        Some(value) => Some(ctx.mod_signal(value, line, true)?),
        None if sync_freq.is_some() => None,
        None if !has_sync => Some(ctx.const_mod(0.0)),
        None if ctx.in_post() => {
            return Err(Error::at(
                line,
                "osc sync.pitch is required after bus (or use sync.freq)",
            ));
        }
        None => Some(ctx.default_voice_pitch(line)?),
    };
    let seed = match map.get("seed") {
        Some(value) => ctx.integer(value, line)?,
        None => 0,
    };
    let fm = match map.get("fm") {
        Some(value) => Some(ctx.mod_signal(value, line, false)?),
        None => None,
    };
    let amp = match map.get("amp") {
        Some(value) => Some(ctx.mod_amp(value, line)?),
        None => None,
    };
    let node_index = ctx.node_index();
    Ok(Box::new(OscSpec {
        wave,
        pitch,
        freq,
        pw,
        detune,
        phase,
        free,
        sync,
        sync_pitch,
        sync_freq,
        seed,
        fm,
        amp,
        node_index,
        line,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(wave: OscWave, freq: f64, sr: f64, n: usize) -> Vec<f64> {
        let mut osc = Osc::new(wave, sr, 0.0, 1234);
        (0..n)
            .map(|_| osc.process(freq, 0.0, 0.5, 0.0, 0.0, false, freq))
            .collect()
    }

    #[test]
    fn all_waves_stay_in_range() {
        for wave in [
            OscWave::Sine,
            OscWave::Tri,
            OscWave::Saw,
            OscWave::Pulse,
            OscWave::Noise,
            OscWave::Pink,
            OscWave::Brown,
        ] {
            for &freq in &[1.0, 55.0, 440.0, 5000.0, 20000.0] {
                for &sr in &[8.0, 8000.0, 48000.0] {
                    for value in render(wave, freq, sr, 500) {
                        assert!(
                            (-1.0001..=1.0001).contains(&value),
                            "{wave:?} freq={freq} sr={sr}: {value}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn sine_matches_a_reference() {
        let sr = 48000.0;
        let freq = 1000.0;
        let mut osc = Osc::new(OscWave::Sine, sr, 0.0, 0);
        for step in 0..200 {
            let expected = (std::f64::consts::TAU * (step as f64 * freq / sr)).sin();
            let value = osc.process(freq, 0.0, 0.5, 0.0, 0.0, false, freq);
            assert!(
                (value - expected).abs() < 1e-9,
                "{step}: {value} vs {expected}"
            );
        }
    }

    #[test]
    fn detune_spreads_the_two_sub_oscillators() {
        let sr = 48000.0;
        let mut plain = Osc::new(OscWave::Saw, sr, 0.0, 0);
        let mut spread = Osc::new(OscWave::Saw, sr, 0.0, 0);
        let mut differs = false;
        for _ in 0..5000 {
            let a = plain.process(220.0, 0.0, 0.5, 0.0, 0.0, false, 220.0);
            let b = spread.process(220.0, 0.25, 0.5, 0.0, 0.0, false, 220.0);
            if (a - b).abs() > 1e-9 {
                differs = true;
            }
        }
        assert!(differs, "detune had no effect");
    }

    fn high_frequency_ratio(samples: &[f64]) -> f64 {
        let rms = (samples.iter().map(|s| s * s).sum::<f64>() / samples.len() as f64).sqrt();
        let diff_rms = (samples
            .windows(2)
            .map(|w| (w[1] - w[0]).powi(2))
            .sum::<f64>()
            / (samples.len() - 1) as f64)
            .sqrt();
        diff_rms / rms.max(1e-12)
    }

    #[test]
    fn pink_and_brown_have_more_low_frequency_energy_than_white() {
        let white = render(OscWave::Noise, 440.0, 48000.0, 40000);
        let pink = render(OscWave::Pink, 440.0, 48000.0, 40000);
        let brown = render(OscWave::Brown, 440.0, 48000.0, 40000);
        let white_hf = high_frequency_ratio(&white);
        let pink_hf = high_frequency_ratio(&pink);
        let brown_hf = high_frequency_ratio(&brown);
        assert!(
            pink_hf < white_hf,
            "pink not darker: {pink_hf} vs {white_hf}"
        );
        assert!(
            brown_hf < pink_hf,
            "brown not darker than pink: {brown_hf} vs {pink_hf}"
        );
    }

    #[test]
    fn noise_is_deterministic_and_seed_dependent() {
        let a = render(OscWave::Noise, 440.0, 48000.0, 64);
        let b = render(OscWave::Noise, 440.0, 48000.0, 64);
        assert_eq!(a, b);
        let mut other = Osc::new(OscWave::Noise, 48000.0, 0.0, 99);
        let c: Vec<f64> = (0..64)
            .map(|_| other.process(440.0, 0.0, 0.5, 0.0, 0.0, false, 440.0))
            .collect();
        assert_ne!(a, c);
    }

    #[test]
    fn fm_and_sync_produce_bounded_output() {
        let mut osc = Osc::new(OscWave::Saw, 48000.0, 0.0, 7);
        for step in 0..2000 {
            let mod_mono = (step as f64 * 0.01).sin();
            let value = osc.process(440.0, 0.5, 0.5, 3.0, mod_mono, true, 660.0);
            assert!(value.is_finite() && (-1.0001..=1.0001).contains(&value));
        }
    }

    #[test]
    fn tri_polyblamp_rounds_corners_instead_of_clipping() {
        let mut osc = Osc::new(OscWave::Tri, 100.0, 0.25, 0);
        let peak = osc.process(5.0, 0.0, 0.5, 0.0, 0.0, false, 5.0);
        let expected = 1.0 - (8.0 / 3.0) * 0.05;
        assert!((peak - expected).abs() < 1e-9, "{peak} vs {expected}");
        let mut osc = Osc::new(OscWave::Tri, 100.0, 0.75, 0);
        let trough = osc.process(5.0, 0.0, 0.5, 0.0, 0.0, false, 5.0);
        assert!(
            (trough + expected).abs() < 1e-9,
            "{trough} vs {}",
            -expected
        );
    }

    #[test]
    fn pulse_pw_clamp_stays_in_range_near_nyquist() {
        let sr = 1000.0;
        for &freq in &[450.0, 492.0, 498.0, 500.0] {
            let mut osc = Osc::new(OscWave::Pulse, sr, 0.0, 0);
            for _ in 0..200 {
                let v = osc.process(freq, 0.5, 0.01, 0.0, 0.0, false, freq);
                assert!(
                    (-1.0..=1.0).contains(&v),
                    "pulse overshoot at freq={freq}: {v}"
                );
            }
        }
    }
}
