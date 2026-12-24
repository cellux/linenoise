//! Oscillator with split detune, thru-zero FM, hard sync, PWM, selectable
//! band-limiting (`polyblep` or `none`), and deterministic noise.
//!
//! `saw`, `tri`, and `pulse` (`square` is an alias) share their ideal waveform
//! definitions with the LFO shapes in [`crate::signal`]. At matching phase
//! values, `bandlimit=none` agrees sample-for-sample with the stateless LFO
//! evaluator.

use crate::dsp::{
    collect_params, mod_or_default, pop_frame, BlockCtx, CompileCtx, DspProcessor, DspSpec,
    EnvEffect, Frame, InstanceCtx, ModId, ProcessCtx, BLOCK_SIZE,
};
use crate::error::{Error, Result};
use crate::params::midi_to_freq;
use crate::signal::{ideal_pulse, ideal_saw, ideal_sine, ideal_tri};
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
    /// Parse a waveform name. `square` is an alias of `pulse`.
    pub fn parse(name: &str) -> Option<OscWave> {
        match name {
            "sine" => Some(OscWave::Sine),
            "tri" => Some(OscWave::Tri),
            "saw" => Some(OscWave::Saw),
            "pulse" | "square" => Some(OscWave::Pulse),
            "noise" => Some(OscWave::Noise),
            "pink" => Some(OscWave::Pink),
            "brown" => Some(OscWave::Brown),
            _ => None,
        }
    }

    /// True when the waveform is one of the shared ideal periodic shapes whose
    /// output is affected by `bandlimit`.
    fn is_periodic(self) -> bool {
        matches!(self, OscWave::Saw | OscWave::Pulse | OscWave::Tri)
    }
}

/// Selectable band-limiting mode for the oscillator's discontinuous shapes.
///
/// Only `saw`, `tri`, and `pulse` are affected; `sine` and the noise colors
/// ignore the setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BandLimit {
    /// PolyBLEP step correction for saw/pulse and PolyBLAMP slope correction
    /// for triangle (the default).
    PolyBlep,
    /// Raw, uncorrected waveforms.
    None,
}

impl BandLimit {
    /// Parse a `bandlimit` value.
    pub fn parse(name: &str) -> Option<BandLimit> {
        match name {
            "polyblep" => Some(BandLimit::PolyBlep),
            "none" => Some(BandLimit::None),
            _ => None,
        }
    }
}

/// A 2-tap PolyBLEP step residual for normalized phase `t` and step size
/// `dt = freq / sr`.
#[inline(always)]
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
#[inline(always)]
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

/// PolyBLEP with precomputed `inv_dt = 1.0 / dt` (caller guarantees `0 < dt < 0.5`).
#[inline(always)]
fn poly_blep_fast(t: f64, dt: f64, inv_dt: f64) -> f64 {
    if t < dt {
        let x = t * inv_dt;
        x + x - x * x - 1.0
    } else if t > 1.0 - dt {
        let x = (t - 1.0) * inv_dt;
        x * x + x + x + 1.0
    } else {
        0.0
    }
}

/// PolyBLAMP with precomputed `inv_dt = 1.0 / dt` (caller guarantees `0 < dt < 0.5`).
#[inline(always)]
fn poly_blamp_fast(t: f64, dt: f64, inv_dt: f64) -> f64 {
    if t < dt {
        let x = t * inv_dt - 1.0;
        (-1.0 / 3.0) * x * x * x
    } else if t > 1.0 - dt {
        let x = (t - 1.0) * inv_dt + 1.0;
        (1.0 / 3.0) * x * x * x
    } else {
        0.0
    }
}

/// Advance a phase in `[0, 1)` by `dt` in `[0, 1)`.
#[inline(always)]
fn advance_phase(p: f64, dt: f64) -> f64 {
    let next = p + dt;
    if next >= 1.0 {
        next - 1.0
    } else {
        next
    }
}

/// One bipolar triangle cycle.
#[inline(always)]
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
    bandlimit: BandLimit,
    inv_sr: f64,
    phase_hi: f64,
    phase_lo: f64,
    master: f64,
    last_detune: f64,
    detune_ratio: f64,
    detune_inv_ratio: f64,
    rng: u64,
    seed: u64,
    pink: [f64; 7],
    brown: f64,
}

impl Osc {
    /// Create an oscillator with initial phase in cycles and a PRNG seed state.
    pub fn new(
        wave: OscWave,
        bandlimit: BandLimit,
        sr: f64,
        initial_phase: f64,
        seed: u64,
    ) -> Self {
        let phase = wrap_unit(initial_phase);
        Osc {
            wave,
            bandlimit,
            inv_sr: 1.0 / sr,
            phase_hi: phase,
            phase_lo: phase,
            master: 0.0,
            last_detune: 0.0,
            detune_ratio: 1.0,
            detune_inv_ratio: 1.0,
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
    #[inline]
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
                let dt_master = sync_freq * self.inv_sr;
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
            let dt = freq * self.inv_sr;
            (dt, dt)
        } else {
            if detune != self.last_detune {
                let ratio = 2f64.powf(detune / 24.0);
                self.last_detune = detune;
                self.detune_ratio = ratio;
                self.detune_inv_ratio = 1.0 / ratio;
            }
            let base = freq * self.inv_sr;
            (base * self.detune_ratio, base * self.detune_inv_ratio)
        };

        // Sample the current phase first (so a fresh voice starts at the
        // configured initial phase), then advance and wrap into `[0, 1)`.
        let fm_offset = fm * mod_mono;
        let out = if detune == 0.0 && self.phase_hi == self.phase_lo {
            let p = if fm_offset == 0.0 {
                self.phase_hi
            } else {
                wrap_unit(self.phase_hi + fm_offset)
            };
            let value = self.wave_value(p, dt_hi, pw);
            let next = wrap_unit(self.phase_hi + dt_hi);
            self.phase_hi = next;
            self.phase_lo = next;
            value
        } else {
            let (p_hi, p_lo) = if fm_offset == 0.0 {
                (self.phase_hi, self.phase_lo)
            } else {
                (
                    wrap_unit(self.phase_hi + fm_offset),
                    wrap_unit(self.phase_lo + fm_offset),
                )
            };
            let value = 0.5 * (self.wave_value(p_hi, dt_hi, pw) + self.wave_value(p_lo, dt_lo, pw));
            self.phase_hi = wrap_unit(self.phase_hi + dt_hi);
            self.phase_lo = wrap_unit(self.phase_lo + dt_lo);
            value
        };

        if sync {
            let dt_master = sync_freq * self.inv_sr;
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

    #[inline(always)]
    fn wave_value(&self, p: f64, dt: f64, pw: f64) -> f64 {
        match self.wave {
            OscWave::Sine => ideal_sine(p),
            OscWave::Saw => {
                if self.bandlimit == BandLimit::None {
                    return ideal_saw(p);
                }
                ideal_saw(p) - poly_blep(p, dt)
            }
            OscWave::Pulse => {
                if self.bandlimit == BandLimit::None {
                    return ideal_pulse(p, pw);
                }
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
                if self.bandlimit == BandLimit::None {
                    return ideal_tri(p);
                }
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

    /// Specialized block renderer when `freq`, `detune`, `pw`, and `amp` are
    /// constant across the block and neither FM nor hard sync is active.
    #[inline]
    fn process_static_block(
        &mut self,
        out: &mut [Frame],
        freq: f64,
        detune: f64,
        pw: f64,
        amp: f64,
    ) {
        match self.wave {
            OscWave::Noise => {
                for dst in out {
                    let v = self.noise_sample() * amp;
                    *dst = [v, v];
                }
                return;
            }
            OscWave::Pink => {
                for dst in out {
                    let v = self.pink_sample() * amp;
                    *dst = [v, v];
                }
                return;
            }
            OscWave::Brown => {
                for dst in out {
                    let v = self.brown_sample() * amp;
                    *dst = [v, v];
                }
                return;
            }
            _ => {}
        }

        if detune == 0.0 && self.phase_hi == self.phase_lo {
            let dt = freq * self.inv_sr;
            let mut p = self.phase_hi;
            match self.wave {
                OscWave::Sine => {
                    let (mut s, mut c) = (std::f64::consts::TAU * p).sin_cos();
                    let (sd, cd) = (std::f64::consts::TAU * dt).sin_cos();
                    for dst in out.iter_mut() {
                        let v = s * amp;
                        *dst = [v, v];
                        let ns = s * cd + c * sd;
                        c = c * cd - s * sd;
                        s = ns;
                    }
                    p = wrap_unit(p + out.len() as f64 * dt);
                }
                OscWave::Saw => {
                    for dst in out {
                        let raw = if self.bandlimit == BandLimit::None {
                            ideal_saw(p)
                        } else {
                            ideal_saw(p) - poly_blep(p, dt)
                        };
                        let v = raw * amp;
                        *dst = [v, v];
                        p = wrap_unit(p + dt);
                    }
                }
                OscWave::Pulse => {
                    let pw_eff = if self.bandlimit == BandLimit::None {
                        None
                    } else if dt > 0.0 && dt < 0.5 {
                        Some(pw.clamp(dt.max(0.01), (1.0 - dt).min(0.99)))
                    } else {
                        Some(pw.clamp(0.01, 0.99))
                    };
                    for dst in out {
                        let raw = match pw_eff {
                            None => ideal_pulse(p, pw),
                            Some(pw_eff) => {
                                let base = if p < pw_eff { 1.0 } else { -1.0 };
                                base + poly_blep(p, dt) - poly_blep(wrap_unit(p - pw_eff), dt)
                            }
                        };
                        let v = raw * amp;
                        *dst = [v, v];
                        p = wrap_unit(p + dt);
                    }
                }
                OscWave::Tri => {
                    if self.bandlimit == BandLimit::None {
                        for dst in out {
                            let v = ideal_tri(p) * amp;
                            *dst = [v, v];
                            p = wrap_unit(p + dt);
                        }
                    } else {
                        let slope_change = 8.0 * dt;
                        for dst in out {
                            let raw = naive_tri(p)
                                - poly_blamp(wrap_unit(p - 0.25), dt) * slope_change
                                + poly_blamp(wrap_unit(p - 0.75), dt) * slope_change;
                            let v = raw.clamp(-1.0, 1.0) * amp;
                            *dst = [v, v];
                            p = wrap_unit(p + dt);
                        }
                    }
                }
                OscWave::Noise | OscWave::Pink | OscWave::Brown => unreachable!(),
            }
            self.phase_hi = p;
            self.phase_lo = p;
            return;
        }

        if detune != self.last_detune {
            let ratio = 2f64.powf(detune / 24.0);
            self.last_detune = detune;
            self.detune_ratio = ratio;
            self.detune_inv_ratio = 1.0 / ratio;
        }
        let base = freq * self.inv_sr;
        let (dt_hi, dt_lo) = if detune == 0.0 {
            (base, base)
        } else {
            (base * self.detune_ratio, base * self.detune_inv_ratio)
        };
        let mut p_hi = self.phase_hi;
        let mut p_lo = self.phase_lo;
        let half_amp = 0.5 * amp;
        // Uncorrected periodic waveforms: one shared ideal evaluator per
        // sub-oscillator, independent of the PolyBLEP/PolyBLAMP branches below.
        if self.bandlimit == BandLimit::None && self.wave.is_periodic() {
            let ideal = |p: f64| match self.wave {
                OscWave::Saw => ideal_saw(p),
                OscWave::Pulse => ideal_pulse(p, pw),
                OscWave::Tri => ideal_tri(p),
                _ => unreachable!(),
            };
            for dst in out {
                let v = (ideal(p_hi) + ideal(p_lo)) * half_amp;
                *dst = [v, v];
                p_hi = wrap_unit(p_hi + dt_hi);
                p_lo = wrap_unit(p_lo + dt_lo);
            }
            self.phase_hi = p_hi;
            self.phase_lo = p_lo;
            return;
        }
        match self.wave {
            OscWave::Sine => {
                let (mut s_hi, mut c_hi) = (std::f64::consts::TAU * p_hi).sin_cos();
                let (sd_hi, cd_hi) = (std::f64::consts::TAU * dt_hi).sin_cos();
                let (mut s_lo, mut c_lo) = (std::f64::consts::TAU * p_lo).sin_cos();
                let (sd_lo, cd_lo) = (std::f64::consts::TAU * dt_lo).sin_cos();
                for dst in out.iter_mut() {
                    let v = (s_hi + s_lo) * half_amp;
                    *dst = [v, v];
                    let ns_hi = s_hi * cd_hi + c_hi * sd_hi;
                    c_hi = c_hi * cd_hi - s_hi * sd_hi;
                    s_hi = ns_hi;
                    let ns_lo = s_lo * cd_lo + c_lo * sd_lo;
                    c_lo = c_lo * cd_lo - s_lo * sd_lo;
                    s_lo = ns_lo;
                }
                p_hi = wrap_unit(p_hi + out.len() as f64 * dt_hi);
                p_lo = wrap_unit(p_lo + out.len() as f64 * dt_lo);
            }
            OscWave::Saw => {
                if dt_hi > 0.0 && dt_hi < 0.5 && dt_lo > 0.0 && dt_lo < 0.5 {
                    let inv_hi = 1.0 / dt_hi;
                    let inv_lo = 1.0 / dt_lo;
                    for dst in out {
                        let a = 2.0 * p_hi - 1.0 - poly_blep_fast(p_hi, dt_hi, inv_hi);
                        let b = 2.0 * p_lo - 1.0 - poly_blep_fast(p_lo, dt_lo, inv_lo);
                        let v = (a + b) * half_amp;
                        *dst = [v, v];
                        p_hi = advance_phase(p_hi, dt_hi);
                        p_lo = advance_phase(p_lo, dt_lo);
                    }
                } else {
                    for dst in out {
                        let a = 2.0 * p_hi - 1.0 - poly_blep(p_hi, dt_hi);
                        let b = 2.0 * p_lo - 1.0 - poly_blep(p_lo, dt_lo);
                        let v = (a + b) * half_amp;
                        *dst = [v, v];
                        p_hi = wrap_unit(p_hi + dt_hi);
                        p_lo = wrap_unit(p_lo + dt_lo);
                    }
                }
            }
            OscWave::Pulse => {
                let pw_hi = if dt_hi > 0.0 && dt_hi < 0.5 {
                    pw.clamp(dt_hi.max(0.01), (1.0 - dt_hi).min(0.99))
                } else {
                    pw.clamp(0.01, 0.99)
                };
                let pw_lo = if dt_lo > 0.0 && dt_lo < 0.5 {
                    pw.clamp(dt_lo.max(0.01), (1.0 - dt_lo).min(0.99))
                } else {
                    pw.clamp(0.01, 0.99)
                };
                for dst in out {
                    let a = (if p_hi < pw_hi { 1.0 } else { -1.0 }) + poly_blep(p_hi, dt_hi)
                        - poly_blep(wrap_unit(p_hi - pw_hi), dt_hi);
                    let b = (if p_lo < pw_lo { 1.0 } else { -1.0 }) + poly_blep(p_lo, dt_lo)
                        - poly_blep(wrap_unit(p_lo - pw_lo), dt_lo);
                    let v = (a + b) * half_amp;
                    *dst = [v, v];
                    p_hi = wrap_unit(p_hi + dt_hi);
                    p_lo = wrap_unit(p_lo + dt_lo);
                }
            }
            OscWave::Tri => {
                let sc_hi = 8.0 * dt_hi;
                let sc_lo = 8.0 * dt_lo;
                if dt_hi > 0.0 && dt_hi < 0.5 && dt_lo > 0.0 && dt_lo < 0.5 {
                    let inv_hi = 1.0 / dt_hi;
                    let inv_lo = 1.0 / dt_lo;
                    for dst in out {
                        let a = (naive_tri(p_hi)
                            - poly_blamp_fast(
                                if p_hi >= 0.25 {
                                    p_hi - 0.25
                                } else {
                                    p_hi + 0.75
                                },
                                dt_hi,
                                inv_hi,
                            ) * sc_hi
                            + poly_blamp_fast(
                                if p_hi >= 0.75 {
                                    p_hi - 0.75
                                } else {
                                    p_hi + 0.25
                                },
                                dt_hi,
                                inv_hi,
                            ) * sc_hi)
                            .clamp(-1.0, 1.0);
                        let b = (naive_tri(p_lo)
                            - poly_blamp_fast(
                                if p_lo >= 0.25 {
                                    p_lo - 0.25
                                } else {
                                    p_lo + 0.75
                                },
                                dt_lo,
                                inv_lo,
                            ) * sc_lo
                            + poly_blamp_fast(
                                if p_lo >= 0.75 {
                                    p_lo - 0.75
                                } else {
                                    p_lo + 0.25
                                },
                                dt_lo,
                                inv_lo,
                            ) * sc_lo)
                            .clamp(-1.0, 1.0);
                        let v = (a + b) * half_amp;
                        *dst = [v, v];
                        p_hi = advance_phase(p_hi, dt_hi);
                        p_lo = advance_phase(p_lo, dt_lo);
                    }
                } else {
                    for dst in out {
                        let a = (naive_tri(p_hi)
                            - poly_blamp(wrap_unit(p_hi - 0.25), dt_hi) * sc_hi
                            + poly_blamp(wrap_unit(p_hi - 0.75), dt_hi) * sc_hi)
                            .clamp(-1.0, 1.0);
                        let b = (naive_tri(p_lo)
                            - poly_blamp(wrap_unit(p_lo - 0.25), dt_lo) * sc_lo
                            + poly_blamp(wrap_unit(p_lo - 0.75), dt_lo) * sc_lo)
                            .clamp(-1.0, 1.0);
                        let v = (a + b) * half_amp;
                        *dst = [v, v];
                        p_hi = wrap_unit(p_hi + dt_hi);
                        p_lo = wrap_unit(p_lo + dt_lo);
                    }
                }
            }
            OscWave::Noise | OscWave::Pink | OscWave::Brown => unreachable!(),
        }
        self.phase_hi = p_hi;
        self.phase_lo = p_lo;
    }
}

#[derive(Debug, Clone, Copy)]
struct OscSpec {
    wave: OscWave,
    bandlimit: BandLimit,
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
            self.bandlimit,
            ctx.sr,
            initial,
            seed64(
                self.seed,
                ctx.voice_index,
                ctx.unison_index,
                self.node_index,
            ),
        );
        Box::new(OscProcessor {
            spec: *self,
            state,
            last_pitch: f64::NAN,
            cached_freq: 0.0,
            last_sync_pitch: f64::NAN,
            cached_sync_freq: 0.0,
        })
    }
}

struct OscProcessor {
    spec: OscSpec,
    state: Osc,
    last_pitch: f64,
    cached_freq: f64,
    last_sync_pitch: f64,
    cached_sync_freq: f64,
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
                let pitch = ctx
                    .eval_mod(self.spec.pitch.expect("pitch or freq"), line)?
                    .clamp(0.0, 127.0);
                if pitch != self.last_pitch {
                    self.last_pitch = pitch;
                    self.cached_freq = midi_to_freq(pitch);
                }
                self.cached_freq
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
                    let sync_pitch = ctx
                        .eval_mod(self.spec.sync_pitch.expect("sync.pitch or sync.freq"), line)?
                        .clamp(0.0, 127.0);
                    if sync_pitch != self.last_sync_pitch {
                        self.last_sync_pitch = sync_pitch;
                        self.cached_sync_freq = midi_to_freq(sync_pitch);
                    }
                    self.cached_sync_freq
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

    fn process_block(
        &mut self,
        stack: &mut Vec<[Frame; BLOCK_SIZE]>,
        ctx: &BlockCtx,
        need: usize,
        _produces: usize,
        line: usize,
    ) -> Result<()> {
        let len = ctx.len();

        // Fast path: non-FM, non-sync oscillator with constant pitch/freq, pw,
        // detune, and amp (the vast majority of voices).
        if self.spec.fm.is_none() {
            let static_freq = match self.spec.freq {
                Some(id) => ctx.const_mod(id).map(|f| f.max(0.0)),
                None => ctx
                    .const_mod(self.spec.pitch.expect("pitch or freq"))
                    .map(|p| {
                        let p = p.clamp(0.0, 127.0);
                        if p != self.last_pitch {
                            self.last_pitch = p;
                            self.cached_freq = midi_to_freq(p);
                        }
                        self.cached_freq
                    }),
            };
            let static_pw = ctx.const_mod(self.spec.pw).map(|v| v.clamp(0.01, 0.99));
            let static_detune = ctx.const_mod(self.spec.detune).map(|v| v.max(0.0));
            let static_sync = ctx.const_mod(self.spec.sync);
            let static_amp = match self.spec.amp {
                Some(id) => ctx.const_mod(id),
                None => Some(1.0),
            };
            if let (Some(freq), Some(pw), Some(detune), Some(0.0), Some(amp)) = (
                static_freq,
                static_pw,
                static_detune,
                static_sync,
                static_amp,
            ) {
                let mut out = [[0.0; 2]; BLOCK_SIZE];
                self.state
                    .process_static_block(&mut out[..len], freq, detune, pw, amp);
                stack.push(out);
                return Ok(());
            }
        }

        // General block path: batch-evaluate any dynamic mod tracks once per
        // block, avoiding per-sample virtual dispatch.
        if stack.len() < need {
            return Err(Error::at(line, "stack underflow"));
        }
        let mod_buf_frames = if self.spec.fm.is_some() {
            Some(stack.pop().unwrap())
        } else {
            None
        };

        let mut freq_buf = [0.0f64; BLOCK_SIZE];
        match self.spec.freq {
            Some(id) => {
                ctx.eval_mod_block(id, line, &mut freq_buf)?;
                for v in &mut freq_buf[..len] {
                    *v = v.max(0.0);
                }
            }
            None => {
                let pid = self.spec.pitch.expect("pitch or freq");
                if let Some(p) = ctx.const_mod(pid) {
                    let p = p.clamp(0.0, 127.0);
                    if p != self.last_pitch {
                        self.last_pitch = p;
                        self.cached_freq = midi_to_freq(p);
                    }
                    freq_buf[..len].fill(self.cached_freq);
                } else {
                    ctx.eval_mod_block(pid, line, &mut freq_buf)?;
                    for v in &mut freq_buf[..len] {
                        let p = v.clamp(0.0, 127.0);
                        if p != self.last_pitch {
                            self.last_pitch = p;
                            self.cached_freq = midi_to_freq(p);
                        }
                        *v = self.cached_freq;
                    }
                }
            }
        }

        let static_pw = ctx.const_mod(self.spec.pw).map(|v| v.clamp(0.01, 0.99));
        let mut pw_buf = [0.5f64; BLOCK_SIZE];
        if static_pw.is_none() {
            ctx.eval_mod_block(self.spec.pw, line, &mut pw_buf)?;
        }

        let static_detune = ctx.const_mod(self.spec.detune).map(|v| v.max(0.0));
        let mut detune_buf = [0.0f64; BLOCK_SIZE];
        if static_detune.is_none() {
            ctx.eval_mod_block(self.spec.detune, line, &mut detune_buf)?;
        }

        let mut fm_buf = [0.0f64; BLOCK_SIZE];
        let has_fm = if let Some(id) = self.spec.fm {
            ctx.eval_mod_block(id, line, &mut fm_buf)?;
            true
        } else {
            false
        };

        let static_sync = ctx.const_mod(self.spec.sync);
        let mut sync_buf = [0.0f64; BLOCK_SIZE];
        let any_sync = match static_sync {
            Some(v) => {
                sync_buf[..len].fill(v);
                v != 0.0
            }
            None => {
                ctx.eval_mod_block(self.spec.sync, line, &mut sync_buf)?;
                sync_buf[..len].iter().any(|&v| v != 0.0)
            }
        };
        let mut sync_freq_buf = [0.0f64; BLOCK_SIZE];
        if any_sync {
            match self.spec.sync_freq {
                Some(id) => {
                    ctx.eval_mod_block(id, line, &mut sync_freq_buf)?;
                    for v in &mut sync_freq_buf[..len] {
                        *v = v.max(0.0);
                    }
                }
                None => {
                    let spid = self.spec.sync_pitch.expect("sync.pitch or sync.freq");
                    ctx.eval_mod_block(spid, line, &mut sync_freq_buf)?;
                    for v in &mut sync_freq_buf[..len] {
                        let p = v.clamp(0.0, 127.0);
                        if p != self.last_sync_pitch {
                            self.last_sync_pitch = p;
                            self.cached_sync_freq = midi_to_freq(p);
                        }
                        *v = self.cached_sync_freq;
                    }
                }
            }
        }

        let static_amp = match self.spec.amp {
            Some(id) => ctx.const_mod(id),
            None => Some(1.0),
        };
        let mut amp_buf = [1.0f64; BLOCK_SIZE];
        if let (None, Some(id)) = (static_amp, self.spec.amp) {
            ctx.eval_mod_block(id, line, &mut amp_buf)?;
        }

        let mut out = [[0.0; 2]; BLOCK_SIZE];
        for (i, dst) in out[..len].iter_mut().enumerate() {
            let mod_mono = match &mod_buf_frames {
                Some(buf) => 0.5 * (buf[i][0] + buf[i][1]),
                None => 0.0,
            };
            let pw = static_pw.unwrap_or_else(|| pw_buf[i].clamp(0.01, 0.99));
            let detune = static_detune.unwrap_or_else(|| detune_buf[i].max(0.0));
            let fm_index = if has_fm { fm_buf[i] } else { 0.0 };
            let sync = any_sync && sync_buf[i] != 0.0;
            let amp = static_amp.unwrap_or(amp_buf[i]);
            let val = self.state.process(
                freq_buf[i],
                detune,
                pw,
                fm_index,
                mod_mono,
                sync,
                sync_freq_buf[i],
            ) * amp;
            *dst = [val, val];
        }
        stack.push(out);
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
            "bandlimit",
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
    let bandlimit = match map.get("bandlimit") {
        Some(value) => {
            let expanded = ctx.expand_plain(value, line)?;
            BandLimit::parse(&expanded).ok_or_else(|| {
                Error::at(line, format!("unknown oscillator bandlimit '{}'", expanded))
            })?
        }
        None => BandLimit::PolyBlep,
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
        bandlimit,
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
        render_bl(wave, BandLimit::PolyBlep, freq, sr, 0.5, n)
    }

    fn render_bl(
        wave: OscWave,
        bandlimit: BandLimit,
        freq: f64,
        sr: f64,
        pw: f64,
        n: usize,
    ) -> Vec<f64> {
        let mut osc = Osc::new(wave, bandlimit, sr, 0.0, 1234);
        (0..n)
            .map(|_| osc.process(freq, 0.0, pw, 0.0, 0.0, false, freq))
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
                    for bandlimit in [BandLimit::PolyBlep, BandLimit::None] {
                        for value in render_bl(wave, bandlimit, freq, sr, 0.5, 500) {
                            assert!(
                                (-1.0001..=1.0001).contains(&value),
                                "{wave:?} {bandlimit:?} freq={freq} sr={sr}: {value}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn sine_matches_a_reference() {
        let sr = 48000.0;
        let freq = 1000.0;
        let mut osc = Osc::new(OscWave::Sine, BandLimit::PolyBlep, sr, 0.0, 0);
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
        let mut plain = Osc::new(OscWave::Saw, BandLimit::PolyBlep, sr, 0.0, 0);
        let mut spread = Osc::new(OscWave::Saw, BandLimit::PolyBlep, sr, 0.0, 0);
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
        let mut other = Osc::new(OscWave::Noise, BandLimit::PolyBlep, 48000.0, 0.0, 99);
        let c: Vec<f64> = (0..64)
            .map(|_| other.process(440.0, 0.0, 0.5, 0.0, 0.0, false, 440.0))
            .collect();
        assert_ne!(a, c);
    }

    #[test]
    fn fm_and_sync_produce_bounded_output() {
        let mut osc = Osc::new(OscWave::Saw, BandLimit::PolyBlep, 48000.0, 0.0, 7);
        for step in 0..2000 {
            let mod_mono = (step as f64 * 0.01).sin();
            let value = osc.process(440.0, 0.5, 0.5, 3.0, mod_mono, true, 660.0);
            assert!(value.is_finite() && (-1.0001..=1.0001).contains(&value));
        }
    }

    #[test]
    fn tri_polyblamp_rounds_corners_instead_of_clipping() {
        let mut osc = Osc::new(OscWave::Tri, BandLimit::PolyBlep, 100.0, 0.25, 0);
        let peak = osc.process(5.0, 0.0, 0.5, 0.0, 0.0, false, 5.0);
        let expected = 1.0 - (8.0 / 3.0) * 0.05;
        assert!((peak - expected).abs() < 1e-9, "{peak} vs {expected}");
        let mut osc = Osc::new(OscWave::Tri, BandLimit::PolyBlep, 100.0, 0.75, 0);
        let trough = osc.process(5.0, 0.0, 0.5, 0.0, 0.0, false, 5.0);
        assert!(
            (trough + expected).abs() < 1e-9,
            "{trough} vs {}",
            -expected
        );
    }

    #[test]
    fn square_is_a_pulse_alias_and_bandlimit_parses() {
        assert_eq!(OscWave::parse("pulse"), Some(OscWave::Pulse));
        assert_eq!(OscWave::parse("square"), Some(OscWave::Pulse));
        assert_eq!(OscWave::parse("bogus"), None);
        assert_eq!(BandLimit::parse("polyblep"), Some(BandLimit::PolyBlep));
        assert_eq!(BandLimit::parse("none"), Some(BandLimit::None));
        assert_eq!(BandLimit::parse("oversample"), None);
    }

    #[test]
    fn bandlimit_is_a_noop_for_unaffected_waves() {
        for wave in [OscWave::Sine, OscWave::Noise, OscWave::Pink, OscWave::Brown] {
            let limited = render_bl(wave, BandLimit::PolyBlep, 440.0, 48000.0, 0.5, 256);
            let raw = render_bl(wave, BandLimit::None, 440.0, 48000.0, 0.5, 256);
            assert_eq!(limited, raw, "{wave:?}");
        }
    }

    #[test]
    fn ideal_shapes_match_the_shared_lfo_evaluator() {
        use crate::dsp::lfo::Lfo;
        use crate::signal::LfoShape;
        // A low frequency over a short span keeps total phase below one cycle,
        // so the two accumulators never straddle a wrap or pulse edge and can be
        // compared directly. `pw` is chosen so no sample lands exactly on it.
        let (sr, freq, pw, n) = (48000.0, 100.0, 0.31, 200);
        for (wave, shape) in [
            (OscWave::Sine, LfoShape::Sine),
            (OscWave::Tri, LfoShape::Tri),
            (OscWave::Saw, LfoShape::Saw),
            (OscWave::Pulse, LfoShape::Pulse),
        ] {
            let mut osc = Osc::new(wave, BandLimit::None, sr, 0.0, 0);
            let mut lfo = Lfo::new(shape, sr, 0, 0.0);
            for step in 0..n {
                let a = osc.process(freq, 0.0, pw, 0.0, 0.0, false, freq);
                let b = lfo.process(freq, pw);
                assert!(
                    (a - b).abs() < 1e-9,
                    "{wave:?} step={step}: osc={a} lfo={b}"
                );
            }
        }
    }

    /// Naive DFT power for bins `0..=len/2` of `samples`; every requested bin
    /// lands coherently when `f0 * len / sr` is an integer, so a rectangular
    /// window produces exact line spectra with no inter-bin leakage.
    fn dft_power_spectrum(samples: &[f64]) -> Vec<f64> {
        let n = samples.len();
        let mut out = vec![0.0; n / 2 + 1];
        for (k, dst) in out.iter_mut().enumerate() {
            let w = std::f64::consts::TAU * k as f64 / n as f64;
            let (mut re, mut im) = (0.0, 0.0);
            for (i, &x) in samples.iter().enumerate() {
                let a = w * i as f64;
                re += x * a.cos();
                im -= x * a.sin();
            }
            *dst = (re * re + im * im) / (n as f64 * n as f64);
        }
        out
    }

    /// Total power in bins that are not within one bin of a true `k * f0`
    /// harmonic (i.e. alias energy) for a coherently-windowed render.
    fn alias_energy(samples: &[f64], f0: f64, sr: f64) -> f64 {
        let n = samples.len();
        let bin_hz = sr / n as f64;
        let power = dft_power_spectrum(samples);
        let nyquist_bin = n / 2;
        let mut harmonic = vec![false; power.len()];
        let mut k = 1.0;
        while k * f0 < sr / 2.0 {
            let bin = (k * f0 / bin_hz).round() as usize;
            if bin <= nyquist_bin {
                harmonic[bin] = true;
                if bin > 0 {
                    harmonic[bin - 1] = true;
                }
                if bin < nyquist_bin {
                    harmonic[bin + 1] = true;
                }
            }
            k += 1.0;
        }
        power
            .iter()
            .enumerate()
            .filter(|(i, _)| *i > 0 && *i <= nyquist_bin && !harmonic[*i])
            .map(|(_, &v)| v)
            .sum()
    }

    #[test]
    fn bandlimit_reduces_alias_energy() {
        // 5000 Hz at 48 kHz: `n = 2400` samples covers exactly 250 cycles, so
        // every harmonic and every folded image lands on a DFT bin with no
        // leakage. `saw` and `pulse` follow a 1/k envelope and alias heavily;
        // `tri` rolls off as 1/k^2, so it has far less alias energy to begin
        // with and its 2-point PolyBLAMP correction removes it more modestly.
        let (sr, freq, n) = (48000.0, 5000.0, 2400);
        for wave in [OscWave::Saw, OscWave::Tri, OscWave::Pulse] {
            let raw = render_bl(wave, BandLimit::None, freq, sr, 0.5, n);
            let limited = render_bl(wave, BandLimit::PolyBlep, freq, sr, 0.5, n);
            let raw_energy = alias_energy(&raw, freq, sr);
            let limited_energy = alias_energy(&limited, freq, sr);
            assert!(
                raw_energy > 1e-7,
                "{wave:?}: no alias energy to reduce ({raw_energy})"
            );
            // Saw and pulse should lose almost all alias energy; triangle, whose
            // alias content is already small, must at least halve.
            let (bound, name) = match wave {
                OscWave::Tri => (0.5, "halve"),
                _ => (0.1, "reduce by 10x"),
            };
            assert!(
                limited_energy < bound * raw_energy,
                "{wave:?}: alias energy should {name} \
                 ({limited_energy} vs {raw_energy})"
            );
        }
    }

    #[test]
    fn raw_detuned_static_block_matches_sample_path() {
        for wave in [OscWave::Saw, OscWave::Tri, OscWave::Pulse] {
            for &freq in &[5000.0, 8100.0, 20000.0] {
                let mut block = Osc::new(wave, BandLimit::None, 8000.0, 0.125, 9);
                let mut scalar = block.clone();
                let mut out = [[0.0; 2]; 64];
                block.process_static_block(&mut out, freq, 24.0, 0.25, 1.0);
                for (i, frame) in out.iter().enumerate() {
                    let expected = scalar.process(freq, 24.0, 0.25, 0.0, 0.0, false, 0.0);
                    assert!(
                        (frame[0] - expected).abs() < 1e-12 && frame[1] == frame[0],
                        "{wave:?} freq={freq} sample={i}: frame={frame:?}, expected={expected}"
                    );
                }
            }
        }
    }

    #[test]
    fn pulse_pw_clamp_stays_in_range_near_nyquist() {
        let sr = 1000.0;
        for &freq in &[450.0, 492.0, 498.0, 500.0] {
            let mut osc = Osc::new(OscWave::Pulse, BandLimit::PolyBlep, sr, 0.0, 0);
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
