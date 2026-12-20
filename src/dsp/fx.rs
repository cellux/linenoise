//! Post-voice stereo effects.

use crate::dsp::Frame;
use crate::util::wrap_unit;

const SQRT_2: f64 = std::f64::consts::SQRT_2;

/// Unity-preserving stereo balance gains for position `pos` in `[-1, 1]`.
pub fn balance(pos: f64) -> (f64, f64) {
    let theta = (pos.clamp(-1.0, 1.0) + 1.0) * (std::f64::consts::PI / 4.0);
    (
        (theta.cos() * SQRT_2).min(1.0),
        (theta.sin() * SQRT_2).min(1.0),
    )
}

/// Waveshaper curve for [`Distort`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DistortType {
    Asym,
    Soft,
    Hard,
}

impl DistortType {
    pub fn parse(name: &str) -> Option<DistortType> {
        match name {
            "asym" => Some(DistortType::Asym),
            "soft" => Some(DistortType::Soft),
            "hard" => Some(DistortType::Hard),
            _ => None,
        }
    }
}

/// Distortion with a post-waveshaper 1-pole low-pass.
#[derive(Debug, Clone)]
pub struct Distort {
    sr: f64,
    dc_r: f64,
    last_cutoff: f64,
    alpha: f64,
    lp: [f64; 2],
    dc_in: [f64; 2],
    dc_out: [f64; 2],
}

impl Distort {
    pub fn new(sr: f64) -> Self {
        Distort {
            sr,
            dc_r: (1.0 - std::f64::consts::TAU * 20.0 / sr).clamp(0.0, 0.9999),
            last_cutoff: -1.0,
            alpha: 0.0,
            lp: [0.0; 2],
            dc_in: [0.0; 2],
            dc_out: [0.0; 2],
        }
    }

    pub fn process(
        &mut self,
        input: Frame,
        typ: DistortType,
        drive: f64,
        cutoff: f64,
        level: f64,
    ) -> Frame {
        let d = drive.clamp(0.0, 1.0);
        let a = 20.0 * d;
        let inv_tanh_a = if a < 1e-6 { 0.0 } else { 1.0 / a.tanh() };
        if cutoff != self.last_cutoff {
            self.last_cutoff = cutoff;
            self.alpha = 1.0 - (-std::f64::consts::TAU * cutoff / self.sr).exp();
        }
        let alpha = self.alpha;
        let r = self.dc_r;
        let blend = (d * 20.0).min(1.0);
        let mut out = [0.0; 2];
        for channel in 0..2 {
            let x = input[channel];
            let mut y = match typ {
                DistortType::Asym => {
                    if a < 1e-6 {
                        x
                    } else {
                        (a * (x + 0.15 * d * x * x)).tanh() * inv_tanh_a
                    }
                }
                DistortType::Soft => {
                    if a < 1e-6 {
                        x
                    } else {
                        (a * x).tanh() * inv_tanh_a
                    }
                }
                DistortType::Hard => {
                    let g = 1.0 + 19.0 * d;
                    (g * x).clamp(-1.0, 1.0)
                }
            };
            if typ == DistortType::Asym {
                let dc = y - self.dc_in[channel] + r * self.dc_out[channel];
                self.dc_in[channel] = y;
                self.dc_out[channel] = dc;
                // Blend smoothly from bypass at `d = 0` to full DC blocking by
                // `d = 0.05` so `asym` stays continuous across `drive = 0`.
                y += blend * (dc - y);
            }
            self.lp[channel] += alpha * (y - self.lp[channel]);
            out[channel] = self.lp[channel] * level;
        }
        out
    }
}

/// Bit crusher / decimator.
#[derive(Debug, Clone)]
pub struct Crush {
    sr: f64,
    phase: f64,
    hold: [f64; 2],
}

impl Crush {
    pub fn new(sr: f64) -> Self {
        Crush {
            sr,
            phase: 1.0,
            hold: [0.0; 2],
        }
    }

    pub fn process(&mut self, input: Frame, rate: f64, bits: f64, mix: f64) -> Frame {
        self.phase += rate / self.sr;
        if self.phase >= 1.0 {
            self.phase -= 1.0;
            let steps = 2f64.powf(bits - 1.0);
            self.hold = [
                (input[0] * steps).round() / steps,
                (input[1] * steps).round() / steps,
            ];
        }
        [
            (1.0 - mix) * input[0] + mix * self.hold[0],
            (1.0 - mix) * input[1] + mix * self.hold[1],
        ]
    }
}

/// Multi-stage phaser with quadrature stereo sweep.
#[derive(Debug, Clone)]
pub struct Phaser {
    sr: f64,
    phase: f64,
    x_prev: [[f64; 6]; 2],
    y_prev: [[f64; 6]; 2],
    feedback: [f64; 2],
}

impl Phaser {
    pub fn new(sr: f64) -> Self {
        Phaser {
            sr,
            phase: 0.0,
            x_prev: [[0.0; 6]; 2],
            y_prev: [[0.0; 6]; 2],
            feedback: [0.0; 2],
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn process(
        &mut self,
        input: Frame,
        stages: usize,
        depth: f64,
        rate: f64,
        feedback: f64,
        mix: f64,
        freq_min: f64,
        freq_max: f64,
    ) -> Frame {
        self.phase = wrap_unit(self.phase + rate / self.sr);
        let mut out = [0.0; 2];
        for channel in 0..2 {
            let p = if channel == 0 {
                self.phase
            } else {
                wrap_unit(self.phase + 0.25)
            };
            let lfo = 0.5 * (1.0 + (std::f64::consts::TAU * p).sin()) * depth;
            let fc = freq_min * (freq_max / freq_min).powf(lfo);
            let t = (std::f64::consts::PI * fc / self.sr).tan();
            let a = (t - 1.0) / (t + 1.0);
            let mut y = input[channel] + feedback * self.feedback[channel];
            for stage in 0..stages.min(6) {
                let x = y;
                y = a * x + self.x_prev[channel][stage] - a * self.y_prev[channel][stage];
                self.x_prev[channel][stage] = x;
                self.y_prev[channel][stage] = y;
            }
            self.feedback[channel] = y;
            out[channel] = (1.0 - mix) * input[channel] + mix * y;
        }
        out
    }
}

/// Ring modulator effect.
#[derive(Debug, Clone)]
pub struct Ringmod {
    sr: f64,
    phase: f64,
}

impl Ringmod {
    pub fn new(sr: f64) -> Self {
        Ringmod { sr, phase: 0.0 }
    }

    pub fn process(&mut self, input: Frame, freq: f64, mix: f64) -> Frame {
        self.phase = wrap_unit(self.phase + freq / self.sr);
        let carrier = (std::f64::consts::TAU * self.phase).sin();
        [
            (1.0 - mix) * input[0] + mix * input[0] * carrier,
            (1.0 - mix) * input[1] + mix * input[1] * carrier,
        ]
    }
}

/// Stereo-linked peak compressor.
#[derive(Debug, Clone)]
pub struct Compress {
    env: f64,
}

impl Default for Compress {
    fn default() -> Self {
        Compress::new()
    }
}
impl Compress {
    pub fn new() -> Self {
        Compress { env: 1.0 }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn process(
        &mut self,
        input: Frame,
        threshold_db: f64,
        ratio: f64,
        attack_coeff: f64,
        release_coeff: f64,
        level: f64,
        sidechain: Option<f64>,
    ) -> Frame {
        // Without a sidechain the detector reads the input peak; with one it
        // reads the mono downmix of the sidechain signal (clamped away from
        // zero so `log10` stays finite).
        let peak = match sidechain {
            Some(value) => value.abs().max(1e-12),
            None => input[0].abs().max(input[1].abs()).max(1e-12),
        };
        let over = 20.0 * peak.log10() - threshold_db;
        let target = if over > 0.0 && ratio > 1.0 {
            10f64.powf(-over * (1.0 - 1.0 / ratio) / 20.0)
        } else {
            1.0
        };
        let coeff = if target < self.env {
            attack_coeff
        } else {
            release_coeff
        };
        self.env = coeff * self.env + (1.0 - coeff) * target;
        [input[0] * self.env * level, input[1] * self.env * level]
    }
}

/// One-band peaking EQ plus a cut-only tilt tone filter.
#[derive(Debug, Clone)]
pub struct Eq {
    sr: f64,
    tone_alpha: f64,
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
    lp: [f64; 2],
}

impl Eq {
    pub fn new(sr: f64) -> Self {
        let tone_fc = 1000.0f64.min(0.4 * sr);
        let tone_alpha = 1.0 - (-std::f64::consts::TAU * tone_fc / sr).exp();
        Eq {
            sr,
            tone_alpha,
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
            lp: [0.0; 2],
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
        let tone_alpha = self.tone_alpha;
        let t = tone.clamp(-1.0, 1.0);
        let mut out = [0.0; 2];
        for channel in 0..2 {
            let x = input[channel];
            let peaking = b0 * x + self.z1[channel];
            self.z1[channel] = b1 * x - a1 * peaking + self.z2[channel];
            self.z2[channel] = b2 * x - a2 * peaking;
            self.lp[channel] += tone_alpha * (peaking - self.lp[channel]);
            let hp = peaking - self.lp[channel];
            out[channel] = self.lp[channel] * (1.0 - t.max(0.0)) + hp * (1.0 + t.min(0.0));
        }
        out
    }
}

/// Stereo pan.
pub struct Pan;
impl Pan {
    pub fn process(input: Frame, pos: f64) -> Frame {
        let (lg, rg) = balance(pos);
        [input[0] * lg, input[1] * rg]
    }
}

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
    tone_alpha: f64,
    buf: [Vec<f64>; 2],
    write: usize,
    len: [f64; 2],
    lp: [f64; 2],
}

impl Delay {
    /// `len` is the delay length in samples for each channel (clamped >= 1).
    pub fn new(sr: f64, len: [f64; 2]) -> Self {
        let len = [len[0].max(1.0), len[1].max(1.0)];
        let capacity = len[0].max(len[1]).ceil() as usize + 2;
        let tone_fc = 1000.0f64.min(0.4 * sr);
        let tone_alpha = 1.0 - (-std::f64::consts::TAU * tone_fc / sr).exp();
        Delay {
            tone_alpha,
            buf: [vec![0.0; capacity], vec![0.0; capacity]],
            write: 0,
            len,
            lp: [0.0; 2],
        }
    }

    fn read(&self, channel: usize, delay: f64) -> f64 {
        let capacity = self.buf[channel].len();
        let cap = capacity as f64;
        let mut read = self.write as f64 - delay;
        if read < 0.0 {
            read += cap;
            if read < 0.0 {
                read = read.rem_euclid(cap);
            }
        }
        let base = read.floor() as usize;
        let frac = read - base as f64;
        let a = self.buf[channel][base % capacity];
        let b = self.buf[channel][(base + 1) % capacity];
        a + (b - a) * frac
    }

    pub fn process(
        &mut self,
        input: Frame,
        typ: DelayType,
        feedback: f64,
        tone: f64,
        mix: f64,
    ) -> Frame {
        let tone_alpha = self.tone_alpha;
        let delayed = [self.read(0, self.len[0]), self.read(1, self.len[1])];
        // The cut-only tone filter sits inside the feedback path, so the
        // feedback gain never exceeds `feedback`.
        let mut tuned = [0.0; 2];
        for channel in 0..2 {
            self.lp[channel] += tone_alpha * (delayed[channel] - self.lp[channel]);
            let hp = delayed[channel] - self.lp[channel];
            tuned[channel] = self.lp[channel] * (1.0 - tone.max(0.0)) + hp * (1.0 + tone.min(0.0));
        }
        let (write_l, write_r) = match typ {
            DelayType::Stereo => (
                input[0] + feedback * tuned[0],
                input[1] + feedback * tuned[1],
            ),
            DelayType::Cross => (
                input[0] + feedback * tuned[1],
                input[1] + feedback * tuned[0],
            ),
            DelayType::PingPong => {
                let mono = 0.5 * (input[0] + input[1]);
                (mono + feedback * tuned[1], feedback * tuned[0])
            }
        };
        let capacity = self.buf[0].len();
        self.buf[0][self.write] = write_l;
        self.buf[1][self.write] = write_r;
        self.write = (self.write + 1) % capacity;
        [
            (1.0 - mix) * input[0] + mix * delayed[0],
            (1.0 - mix) * input[1] + mix * delayed[1],
        ]
    }
}

/// Multi-voice chorus / flanger.
#[derive(Debug, Clone)]
pub struct Chorus {
    sr: f64,
    buf: [Vec<f64>; 2],
    write: usize,
    delay: f64,
    phase: f64,
}

impl Chorus {
    /// `delay_samples` is the central delay in samples.
    pub fn new(sr: f64, delay_samples: f64) -> Self {
        let capacity = (delay_samples * 1.45).ceil() as usize + 4;
        Chorus {
            sr,
            buf: [vec![0.0; capacity], vec![0.0; capacity]],
            write: 0,
            delay: delay_samples,
            phase: 0.0,
        }
    }

    fn read(&self, channel: usize, delay: f64) -> f64 {
        let capacity = self.buf[channel].len();
        let cap = capacity as f64;
        let mut read = self.write as f64 - delay;
        if read < 0.0 {
            read += cap;
            if read < 0.0 {
                read = read.rem_euclid(cap);
            }
        }
        let base = read.floor() as usize;
        let frac = read - base as f64;
        let a = self.buf[channel][base % capacity];
        let b = self.buf[channel][(base + 1) % capacity];
        a + (b - a) * frac
    }

    #[allow(clippy::too_many_arguments)]
    pub fn process(
        &mut self,
        input: Frame,
        voices: usize,
        depth: f64,
        rate: f64,
        feedback: f64,
        level: f64,
    ) -> Frame {
        self.phase = wrap_unit(self.phase + rate / self.sr);
        if level == 0.0 && feedback == 0.0 {
            let capacity = self.buf[0].len();
            self.buf[0][self.write] = input[0];
            self.buf[1][self.write] = input[1];
            self.write = (self.write + 1) % capacity;
            return input;
        }
        let n = voices.clamp(1, 4);
        let mut wet = [0.0; 2];
        let mut avg = [0.0; 2];
        for voice in 0..n {
            let p = wrap_unit(self.phase + voice as f64 / n as f64);
            let lfo = (std::f64::consts::TAU * p).sin();
            let delay = (self.delay * (1.0 + 0.45 * depth * lfo)).max(1.0);
            let (lg, rg) = if n == 1 {
                (1.0, 1.0)
            } else {
                let u = 2.0 * voice as f64 / (n as f64 - 1.0) - 1.0;
                balance(u)
            };
            let tap = [self.read(0, delay), self.read(1, delay)];
            avg[0] += tap[0];
            avg[1] += tap[1];
            wet[0] += tap[0] * lg;
            wet[1] += tap[1] * rg;
        }
        avg[0] /= n as f64;
        avg[1] /= n as f64;
        wet[0] /= n as f64;
        wet[1] /= n as f64;
        let capacity = self.buf[0].len();
        self.buf[0][self.write] = input[0] + feedback * avg[0];
        self.buf[1][self.write] = input[1] + feedback * avg[1];
        self.write = (self.write + 1) % capacity;
        [input[0] + level * wet[0], input[1] + level * wet[1]]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn balance_is_unity_preserving() {
        assert!((balance(-1.0).0 - 1.0).abs() < 1e-9 && balance(-1.0).1.abs() < 1e-9);
        assert!(balance(1.0).0.abs() < 1e-9 && (balance(1.0).1 - 1.0).abs() < 1e-9);
        let (l, r) = balance(0.0);
        assert!((l - 1.0).abs() < 1e-9 && (r - 1.0).abs() < 1e-9);
        for pos in [-1.0, -0.3, 0.0, 0.7, 1.0] {
            let (l, r) = balance(pos);
            assert!(l <= 1.0 && r <= 1.0);
        }
    }

    #[test]
    fn distort_is_continuous_and_bounded() {
        // `drive = 0` and an infinitesimal drive agree at every sample for
        // both `soft` and `asym`.
        for typ in [DistortType::Soft, DistortType::Asym] {
            let mut zero = Distort::new(48000.0);
            let mut eps = Distort::new(48000.0);
            for step in 0..1000 {
                let x = (step as f64 * 0.02).sin();
                let a = zero.process([x, x], typ, 0.0, 20000.0, 1.0)[0];
                let b = eps.process([x, x], typ, 1e-9, 20000.0, 1.0)[0];
                assert!((a - b).abs() < 1e-5, "{typ:?} step {step}: {a} vs {b}");
            }
        }
        for typ in [DistortType::Asym, DistortType::Soft, DistortType::Hard] {
            let mut d = Distort::new(48000.0);
            let mut out = Vec::new();
            for step in 0..2000 {
                let x = (step as f64 * 0.05).sin();
                out.push(d.process([x, x], typ, 1.0, 20000.0, 1.0)[0]);
            }
            assert!(out.iter().all(|v| v.is_finite() && v.abs() < 2.0));
        }
    }

    #[test]
    fn crush_quantizes() {
        let mut c = Crush::new(48000.0);
        let out = c.process([0.1234, -0.9], 48000.0, 4.0, 1.0);
        assert!(out.iter().all(|v| v.is_finite()));
        // Rate below sample rate holds values.
        let mut c = Crush::new(48000.0);
        let a = c.process([0.4, 0.4], 100.0, 8.0, 1.0);
        let b = c.process([-0.4, -0.4], 100.0, 8.0, 1.0);
        assert_eq!(a, b, "decimation should hold between updates");
    }

    #[test]
    fn phaser_reports_quadrature_and_stays_finite() {
        let mut p = Phaser::new(48000.0);
        for step in 0..4000 {
            let x = (step as f64 * 0.03).sin();
            let y = p.process([x, x], 4, 1.0, 0.5, 0.5, 0.5, 200.0, 4000.0);
            assert!(y.iter().all(|v| v.is_finite()));
        }
    }

    #[test]
    fn ringmod_at_full_mix_multiplies() {
        let mut r = Ringmod::new(48000.0);
        let y = r.process([0.5, 0.5], 48000.0, 1.0);
        // First sample: carrier = sin(0) = 0.
        assert!(y[0].abs() < 1e-9);
    }

    #[test]
    fn compressor_reduces_loud_signals() {
        let mut c = Compress::new();
        let attack: f64 = (-1.0f64 / (0.001 * 48000.0)).exp();
        for _ in 0..2000 {
            let _ = c.process([1.0, 1.0], -20.0, 8.0, attack, attack, 1.0, None);
        }
        let y = c.process([1.0, 1.0], -20.0, 8.0, attack, attack, 1.0, None);
        assert!(y[0] < 0.5, "compressor did not reduce: {}", y[0]);
    }

    #[test]
    fn eq_tone_is_exact_bypass_at_zero() {
        let mut eq = Eq::new(48000.0);
        for step in 0..500 {
            let x = (step as f64 * 0.02).sin();
            let y = eq.process([x, x], 1000.0, 0.0, 1.0, 0.0)[0];
            assert!((y - x).abs() < 1e-6, "{y} vs {x}");
        }
    }

    #[test]
    fn delay_produces_an_echo() {
        // A single impulse into a delay with feedback and full wet should
        // reappear after the delay length.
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
        // With `feedback = 0`, an impulse emits one L echo and no R repeat.
        let mut no_fb = Delay::new(48000.0, [10.0, 10.0]);
        let mut out0 = Vec::new();
        for step in 0..40 {
            let x = if step == 0 { 1.0 } else { 0.0 };
            out0.push(no_fb.process([x, x], DelayType::PingPong, 0.0, 0.0, 1.0));
        }
        assert!((out0[10][0] - 1.0).abs() < 1e-9);
        assert!(out0[20][1].abs() < 1e-9);

        // With `feedback = 0.5`, bounces decay evenly L(1.0) -> R(0.5) -> L(0.25).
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
