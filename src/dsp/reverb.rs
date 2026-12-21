//! Stereo algorithmic reverb (input diffusion + 8-line Hadamard FDN).

use crate::dsp::{
    collect_params, mod_duration_or_default, mod_or_default, pop_frame, CompileCtx, DelayLine,
    DspProcessor, DspSpec, Frame, InstanceCtx, ModId, ProcessCtx,
};
use crate::error::{Error, Result};
use crate::util::wrap_unit;

const DIFF_MS: [f64; 4] = [4.77, 3.59, 12.73, 9.31];
const TANK_MS: [f64; 8] = [29.5, 33.1, 37.3, 41.9, 46.7, 52.3, 58.7, 65.9];
const TANK_RATE: [f64; 8] = [0.31, 0.37, 0.43, 0.49, 0.53, 0.59, 0.67, 0.71];

/// Post-tank wet tap gain that brings the FDN's pink-noise wet RMS to unity
/// (within the ±1.5 dB tolerance) at the reference setting.
const FDN_WET_SCALE: f64 = 2.48;

/// The reverb topology.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReverbType {
    /// Input diffusion plus the 8-line Hadamard FDN tank (the default).
    Fdn,
    /// Jon Dattorro's 1997 figure-eight plate/hall reverberator.
    Dattorro,
}

impl ReverbType {
    /// Parse a `type=` value.
    pub fn parse(value: &str, line: usize) -> Result<ReverbType> {
        match value {
            "fdn" => Ok(ReverbType::Fdn),
            "dattorro" => Ok(ReverbType::Dattorro),
            _ => Err(Error::at(line, format!("unknown reverb type '{}'", value))),
        }
    }
}

/// Dattorro's 1997 reference sample rate and delay lengths (in samples at
/// `DATTORRO_REF_SR`).
const DATTORRO_REF_SR: f64 = 29761.0;
const DATTORRO_DIFF: [f64; 4] = [142.0, 107.0, 379.0, 277.0];
const DATTORRO_DIFF_G: [f64; 4] = [0.75, 0.75, 0.625, 0.625];
const DATTORRO_AP1: [f64; 2] = [672.0, 908.0];
const DATTORRO_D1: [f64; 2] = [4453.0, 4217.0];
const DATTORRO_AP2: [f64; 2] = [1800.0, 2656.0];
const DATTORRO_D2: [f64; 2] = [3720.0, 3163.0];
/// Left-channel output taps from Dattorro (1997) Table 2 as
/// `(half, line, offset, sign)`. `line` is `0` for tank delay 1, `1` for decay
/// allpass 2, and `2` for tank delay 2.
const DATTORRO_TAPS_L: [(usize, usize, f64, f64); 7] = [
    (1, 0, 266.0, 1.0),
    (1, 0, 2974.0, 1.0),
    (1, 1, 1913.0, -1.0),
    (1, 2, 1996.0, 1.0),
    (0, 0, 1990.0, -1.0),
    (0, 1, 187.0, -1.0),
    (0, 2, 1066.0, -1.0),
];
/// Right-channel output taps from Dattorro (1997) Table 2.
const DATTORRO_TAPS_R: [(usize, usize, f64, f64); 7] = [
    (0, 0, 353.0, 1.0),
    (0, 0, 3627.0, 1.0),
    (0, 1, 1228.0, -1.0),
    (0, 2, 2673.0, 1.0),
    (1, 0, 2111.0, -1.0),
    (1, 1, 335.0, -1.0),
    (1, 2, 121.0, -1.0),
];

/// Single-channel linearly interpolated delay line for one FDN tank path.
#[derive(Debug, Clone)]
struct MonoDelayLine {
    buf: Vec<f64>,
    write: usize,
}

impl MonoDelayLine {
    fn new(capacity: usize) -> Self {
        MonoDelayLine {
            buf: vec![0.0; capacity],
            write: 0,
        }
    }

    #[inline(always)]
    fn read(&self, delay: f64) -> f64 {
        let capacity = self.buf.len();
        let cap = capacity as f64;
        let mut read = self.write as f64 - delay;
        if read < 0.0 {
            read += cap;
            if read < 0.0 {
                read = read.rem_euclid(cap);
            }
        }
        let base_raw = read as usize;
        let frac = read - base_raw as f64;
        let base = if base_raw < capacity { base_raw } else { 0 };
        let next = if base + 1 < capacity { base + 1 } else { 0 };
        let a = self.buf[base];
        let b = self.buf[next];
        a + (b - a) * frac
    }

    #[inline(always)]
    fn write(&mut self, sample: f64) {
        let capacity = self.buf.len();
        self.buf[self.write] = sample;
        let next = self.write + 1;
        self.write = if next < capacity { next } else { 0 };
    }
}

/// Stereo FDN reverb.
#[derive(Debug, Clone)]
pub struct Reverb {
    sr: f64,
    predelay: Option<DelayLine>,
    predelay_samples: usize,
    diff: Vec<DelayLine>,
    diff_len: [f64; 4],
    tank: Vec<MonoDelayLine>,
    base: [f64; 8],
    lp: [f64; 8],
    phase: [f64; 8],
    last_decay: f64,
    tank_gain: [f64; 8],
}

impl Reverb {
    pub fn new(sr: f64, size: f64, predelay: f64) -> Self {
        let predelay_samples = (predelay * sr).round() as usize;
        let diff_len: [f64; 4] = DIFF_MS.map(|ms| (ms * 0.001 * sr).max(1.0));
        let diff = diff_len
            .iter()
            .map(|len| DelayLine::new(len.ceil() as usize + 2))
            .collect();
        let base: [f64; 8] = TANK_MS.map(|ms| (ms * 0.001 * sr * size).max(1.0));
        let tank = base
            .iter()
            .map(|b| MonoDelayLine::new((b + 0.0008 * sr).ceil() as usize + 4))
            .collect();
        Reverb {
            sr,
            predelay: (predelay_samples > 0).then(|| DelayLine::new(predelay_samples + 2)),
            predelay_samples,
            diff,
            diff_len,
            tank,
            base,
            lp: [0.0; 8],
            phase: [0.0; 8],
            last_decay: f64::NAN,
            tank_gain: [0.0; 8],
        }
    }

    #[allow(clippy::needless_range_loop)]
    pub fn process(
        &mut self,
        input: Frame,
        decay: f64,
        damp: f64,
        mod_depth: f64,
        width: f64,
        mix: f64,
    ) -> Frame {
        let decay = decay.clamp(0.05, 30.0);
        let damp = damp.clamp(0.0, 1.0);
        let mod_depth = mod_depth.clamp(0.0, 1.0);
        let width = width.clamp(0.0, 1.0);
        let mix = mix.clamp(0.0, 1.0);

        // 1. Pre-delay.
        let delayed = if let Some(predelay) = &mut self.predelay {
            let out_l = predelay.read(0, self.predelay_samples as f64);
            let out_r = predelay.read(1, self.predelay_samples as f64);
            predelay.write(input);
            [out_l, out_r]
        } else {
            input
        };

        // 2. Input diffusion: 4 cascaded Schroeder all-passes.
        let mut diffused = delayed;
        for stage in 0..4 {
            let len = self.diff_len[stage];
            let g = 0.5;
            let d = [self.diff[stage].read(0, len), self.diff[stage].read(1, len)];
            let v = [diffused[0] + g * d[0], diffused[1] + g * d[1]];
            self.diff[stage].write(v);
            diffused = [d[0] - g * v[0], d[1] - g * v[1]];
        }

        // 3. Modulated FDN tank.
        let mut d = [0.0f64; 8];
        for index in 0..8 {
            let depth =
                (0.0008 * self.sr * mod_depth).min(0.45 * (self.base[index] - 1.0).max(0.0));
            self.phase[index] = wrap_unit(self.phase[index] + TANK_RATE[index] / self.sr);
            let lfo = (std::f64::consts::TAU * self.phase[index]).sin();
            let read_delay = (self.base[index] + depth * lfo).max(1.0);
            d[index] = self.tank[index].read(read_delay);
        }
        let damp_a = 0.85 * damp;
        if decay != self.last_decay {
            self.last_decay = decay;
            for index in 0..8 {
                self.tank_gain[index] = 10f64.powf(-3.0 * (self.base[index] / self.sr) / decay);
            }
        }
        for index in 0..8 {
            let g = self.tank_gain[index];
            self.lp[index] = (1.0 - damp_a) * (d[index] * g) + damp_a * self.lp[index];
        }
        let mixed = hadamard8(&self.lp);
        let signs = [0.5, -0.5, 0.5, -0.5];
        for index in 0..8 {
            let source = if index < 4 { diffused[0] } else { diffused[1] };
            let injected = source * signs[index % 4];
            self.tank[index].write(mixed[index] + injected);
        }

        // 4. Output taps and width.
        let wet_l = FDN_WET_SCALE * 0.25 * (d[0] + d[2] - d[4] - d[6]);
        let wet_r = FDN_WET_SCALE * 0.25 * (d[1] - d[3] + d[5] - d[7]);
        let m = 0.5 * (wet_l + wet_r);
        let s = 0.5 * (wet_l - wet_r) * width;
        let wet = [m + s, m - s];
        [
            (1.0 - mix) * input[0] + mix * wet[0],
            (1.0 - mix) * input[1] + mix * wet[1],
        ]
    }
}

/// Post-tank wet tap gain for the Dattorro tank bringing its pink-noise wet
/// RMS to unity (within the ±1.5 dB tolerance) at the reference setting.
const DATTORRO_WET_SCALE: f64 = 2.49;

/// Jon Dattorro's 1997 figure-eight plate/hall reverberator.
#[derive(Debug, Clone)]
pub struct DattorroReverb {
    sr: f64,
    predelay: Option<DelayLine>,
    predelay_samples: usize,
    input_diff: Vec<MonoDelayLine>,
    input_len: [f64; 4],
    bw: f64,
    ap1: [MonoDelayLine; 2],
    ap1_len: [f64; 2],
    d1: [MonoDelayLine; 2],
    d1_len: [f64; 2],
    lp: [f64; 2],
    ap2: [MonoDelayLine; 2],
    ap2_len: [f64; 2],
    d2: [MonoDelayLine; 2],
    d2_len: [f64; 2],
    phase: [f64; 2],
    last_decay: f64,
    tank_gain: [f64; 2],
    taps_l: [(usize, usize, f64, f64); 7],
    taps_r: [(usize, usize, f64, f64); 7],
}

impl DattorroReverb {
    pub fn new(sr: f64, size: f64, predelay: f64) -> Self {
        let scale = (sr / DATTORRO_REF_SR) * size;
        let scaled = |reference: f64| (reference * scale).max(1.0);
        let predelay_samples = (predelay * sr).round() as usize;
        let input_len = DATTORRO_DIFF.map(scaled);
        let input_diff = input_len
            .iter()
            .map(|len| MonoDelayLine::new(len.ceil() as usize + 4))
            .collect();
        let ap1_len = DATTORRO_AP1.map(scaled);
        let ap2_len = DATTORRO_AP2.map(scaled);
        let d1_len = DATTORRO_D1.map(scaled);
        let d2_len = DATTORRO_D2.map(scaled);
        let precompute_taps = |raw: [(usize, usize, f64, f64); 7]| {
            raw.map(|(half, line, offset, sign)| {
                let delay = (offset * scale).max(1.0);
                let limit = match line {
                    0 => d1_len[half],
                    1 => ap2_len[half],
                    _ => d2_len[half],
                };
                (half, line, delay.min(limit), sign)
            })
        };
        let taps_l = precompute_taps(DATTORRO_TAPS_L);
        let taps_r = precompute_taps(DATTORRO_TAPS_R);
        // A modulated allpass needs headroom for its LFO excursion.
        let ap_cap = |len: f64| (len * 1.45).ceil() as usize + 4;
        DattorroReverb {
            sr,
            predelay: (predelay_samples > 0).then(|| DelayLine::new(predelay_samples + 2)),
            predelay_samples,
            input_diff,
            input_len,
            bw: 0.0,
            ap1: [
                MonoDelayLine::new(ap_cap(ap1_len[0])),
                MonoDelayLine::new(ap_cap(ap1_len[1])),
            ],
            ap1_len,
            d1: [
                MonoDelayLine::new(d1_len[0].ceil() as usize + 4),
                MonoDelayLine::new(d1_len[1].ceil() as usize + 4),
            ],
            d1_len,
            lp: [0.0; 2],
            ap2: [
                MonoDelayLine::new(ap_cap(ap2_len[0])),
                MonoDelayLine::new(ap_cap(ap2_len[1])),
            ],
            ap2_len,
            d2: [
                MonoDelayLine::new(d2_len[0].ceil() as usize + 4),
                MonoDelayLine::new(d2_len[1].ceil() as usize + 4),
            ],
            d2_len,
            phase: [0.0; 2],
            last_decay: f64::NAN,
            tank_gain: [0.0; 2],
            taps_l,
            taps_r,
        }
    }

    /// Read an output tap on `half` at pre-scaled `delay`.
    #[inline(always)]
    fn tap(&self, half: usize, line: usize, delay: f64) -> f64 {
        match line {
            0 => self.d1[half].read(delay),
            1 => self.ap2[half].read(delay),
            _ => self.d2[half].read(delay),
        }
    }

    pub fn process(
        &mut self,
        input: Frame,
        decay: f64,
        damp: f64,
        mod_depth: f64,
        width: f64,
        mix: f64,
    ) -> Frame {
        let decay = decay.clamp(0.05, 30.0);
        let damp = damp.clamp(0.0, 1.0);
        let mod_depth = mod_depth.clamp(0.0, 1.0);
        let width = width.clamp(0.0, 1.0);
        let mix = mix.clamp(0.0, 1.0);

        // 1. Shared stereo pre-delay, then a mono sum.
        let delayed = if let Some(predelay) = &mut self.predelay {
            let out_l = predelay.read(0, self.predelay_samples as f64);
            let out_r = predelay.read(1, self.predelay_samples as f64);
            predelay.write(input);
            [out_l, out_r]
        } else {
            input
        };
        let mono = 0.5 * (delayed[0] + delayed[1]);

        // 2. Bandwidth 1-pole low-pass (gentle HF pre-damping linked to damp).
        let bw_coef = (1.0 - 0.85 * damp).clamp(0.05, 1.0);
        self.bw += bw_coef * (mono - self.bw);
        let mut diffused = self.bw;

        // 3. Four cascaded input allpass diffusers.
        for (index, line) in self.input_diff.iter_mut().enumerate() {
            let delay = self.input_len[index];
            let g = DATTORRO_DIFF_G[index];
            let d = line.read(delay);
            let v = diffused + g * d;
            line.write(v);
            diffused = d - g * v;
        }

        // 4. Cross-coupled figure-eight tank.
        if decay != self.last_decay {
            self.last_decay = decay;
            let half_time = |h: usize| {
                (self.ap1_len[h] + self.d1_len[h] + self.ap2_len[h] + self.d2_len[h]) / self.sr
            };
            self.tank_gain =
                [0, 1].map(|h| 10f64.powf(-3.0 * half_time(h) / decay).clamp(0.0, 0.9995));
        }
        let gain = self.tank_gain;
        let damp_coef = (0.85 * damp).clamp(0.0, 0.99);
        let d2_prev = [
            self.d2[0].read(self.d2_len[0]),
            self.d2[1].read(self.d2_len[1]),
        ];
        for h in 0..2 {
            // Sum diffused input with the decayed cross-coupled feedback from
            // the opposite half-loop before entering modulated decay allpass #1.
            let tank_in = diffused + gain[h] * d2_prev[1 - h];

            // Modulated decay allpass #1.
            let base = self.ap1_len[h];
            let depth = (0.0008 * self.sr * mod_depth).min(0.45 * (base - 1.0).max(0.0));
            self.phase[h] = wrap_unit(self.phase[h] + (0.5 + 0.17 * h as f64) / self.sr);
            let lfo = (std::f64::consts::TAU * self.phase[h]).sin();
            let delay = (base + depth * lfo).max(1.0);
            let d_ap1 = self.ap1[h].read(delay);
            let v1 = tank_in + 0.70 * d_ap1;
            self.ap1[h].write(v1);
            let ap1_out = d_ap1 - 0.70 * v1;

            // Tank delay #1.
            let d1 = self.d1[h].read(self.d1_len[h]);
            self.d1[h].write(ap1_out);

            // 1-pole damping.
            self.lp[h] = (1.0 - damp_coef) * d1 + damp_coef * self.lp[h];

            // Decay allpass #2.
            let ap2_base = self.ap2_len[h];
            let d_ap2 = self.ap2[h].read(ap2_base);
            let v2 = self.lp[h] + 0.50 * d_ap2;
            self.ap2[h].write(v2);
            let ap2_out = d_ap2 - 0.50 * v2;

            // Tank delay #2.
            self.d2[h].write(ap2_out);
        }

        // 5. Seven-tap stereo output summation (Dattorro 1997 Table 2).
        let mut wet_l = 0.0;
        let mut wet_r = 0.0;
        for &(half, line, delay, sign) in &self.taps_l {
            wet_l += sign * self.tap(half, line, delay);
        }
        for &(half, line, delay, sign) in &self.taps_r {
            wet_r += sign * self.tap(half, line, delay);
        }
        wet_l *= DATTORRO_WET_SCALE / 7.0;
        wet_r *= DATTORRO_WET_SCALE / 7.0;
        let mid = 0.5 * (wet_l + wet_r);
        let side = 0.5 * (wet_l - wet_r) * width;
        let wet = [mid + side, mid - side];
        [
            (1.0 - mix) * input[0] + mix * wet[0],
            (1.0 - mix) * input[1] + mix * wet[1],
        ]
    }
}

/// Unitary normalized 8-point Hadamard transform.
fn hadamard8(values: &[f64; 8]) -> [f64; 8] {
    let mut h = *values;
    let mut index = 0;
    while index < 8 {
        let a = h[index];
        let b = h[index + 1];
        h[index] = a + b;
        h[index + 1] = a - b;
        index += 2;
    }
    for base in [0usize, 4] {
        for index in base..base + 2 {
            let a = h[index];
            let b = h[index + 2];
            h[index] = a + b;
            h[index + 2] = a - b;
        }
    }
    for index in 0..4 {
        let a = h[index];
        let b = h[index + 4];
        h[index] = a + b;
        h[index + 4] = a - b;
    }
    let scale = 1.0 / 8f64.sqrt();
    h.map(|value| value * scale)
}

#[derive(Debug, Clone, Copy)]
struct ReverbSpec {
    topology: ReverbType,
    decay: ModId,
    size: f64,
    predelay: f64,
    damp: ModId,
    mod_depth: ModId,
    width: ModId,
    mix: ModId,
    level: ModId,
    tail: usize,
    line: usize,
}

impl DspSpec for ReverbSpec {
    fn tail_delay_samples(&self) -> usize {
        self.tail
    }

    fn instantiate(&self, ctx: &InstanceCtx) -> Box<dyn DspProcessor> {
        let state = match self.topology {
            ReverbType::Fdn => ReverbState::Fdn(Reverb::new(ctx.sr, self.size, self.predelay)),
            ReverbType::Dattorro => {
                ReverbState::Dattorro(DattorroReverb::new(ctx.sr, self.size, self.predelay))
            }
        };
        Box::new(ReverbProcessor { spec: *self, state })
    }
}

/// Either reverb topology, behind one dynamic processor.
#[derive(Debug, Clone)]
#[allow(clippy::large_enum_variant)]
enum ReverbState {
    Fdn(Reverb),
    Dattorro(DattorroReverb),
}

impl ReverbState {
    fn process(
        &mut self,
        input: Frame,
        decay: f64,
        damp: f64,
        mod_depth: f64,
        width: f64,
        mix: f64,
    ) -> Frame {
        match self {
            ReverbState::Fdn(reverb) => reverb.process(input, decay, damp, mod_depth, width, mix),
            ReverbState::Dattorro(reverb) => {
                reverb.process(input, decay, damp, mod_depth, width, mix)
            }
        }
    }
}

struct ReverbProcessor {
    spec: ReverbSpec,
    state: ReverbState,
}

impl DspProcessor for ReverbProcessor {
    fn process(&mut self, stack: &mut Vec<Frame>, ctx: &ProcessCtx) -> Result<()> {
        let line = self.spec.line;
        let decay = ctx.eval_mod(self.spec.decay, line)?;
        let damp = ctx.eval_mod(self.spec.damp, line)?;
        let mod_depth = ctx.eval_mod(self.spec.mod_depth, line)?;
        let width = ctx.eval_mod(self.spec.width, line)?;
        let mix = ctx.eval_mod(self.spec.mix, line)?;
        let level = ctx.eval_mod(self.spec.level, line)?.max(0.0);
        let input = pop_frame(stack, line)?;
        let mut out = self
            .state
            .process(input, decay, damp, mod_depth, width, mix);
        out[0] *= level;
        out[1] *= level;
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
            "type", "decay", "size", "predelay", "damp", "mod", "width", "mix", "level",
        ],
        line,
    )?;
    ctx.require_stack(1, line, "reverb")?;
    let topology = match map.get("type") {
        Some(value) => {
            let expanded = ctx.expand_plain(value, line)?;
            ReverbType::parse(&expanded, line)?
        }
        None => ReverbType::Fdn,
    };
    let decay = mod_duration_or_default(ctx, &map, "decay", 2.0, line)?;
    let size = match map.get("size") {
        Some(value) => ctx.scalar(value, line)?,
        None => 1.0,
    };
    if !(size.is_finite() && (0.25..=2.0).contains(&size)) {
        return Err(Error::at(line, "reverb size must be within [0.25, 2]"));
    }
    let predelay = match map.get("predelay") {
        Some(value) => ctx.duration(value, line)?,
        None => 0.0,
    };
    if !(predelay.is_finite() && (0.0..=0.5).contains(&predelay)) {
        return Err(Error::at(line, "reverb predelay must be within [0s, 0.5s]"));
    }
    let damp = mod_or_default(ctx, &map, "damp", 0.4, line, false)?;
    let mod_depth = mod_or_default(ctx, &map, "mod", 0.2, line, false)?;
    let width = mod_or_default(ctx, &map, "width", 1.0, line, false)?;
    let mix = mod_or_default(ctx, &map, "mix", 0.3, line, false)?;
    let level = mod_or_default(ctx, &map, "level", 1.0, line, false)?;
    let sr = ctx.sample_rate();
    let predelay_samples = (predelay * sr).round() as usize;
    let tail = predelay_samples
        + match topology {
            ReverbType::Fdn => TANK_MS
                .iter()
                .map(|ms| (ms * 0.001 * sr * size).max(1.0).ceil() as usize)
                .max()
                .unwrap_or(0),
            ReverbType::Dattorro => {
                let scale = (sr / DATTORRO_REF_SR) * size;
                let scaled = |reference: f64| (reference * scale).max(1.0);
                let diff: usize = DATTORRO_DIFF
                    .iter()
                    .map(|r| scaled(*r).ceil() as usize)
                    .sum();
                let half = [0usize, 1]
                    .iter()
                    .map(|&h| {
                        scaled(DATTORRO_AP1[h])
                            + scaled(DATTORRO_D1[h])
                            + scaled(DATTORRO_AP2[h])
                            + scaled(DATTORRO_D2[h])
                    })
                    .fold(0.0f64, f64::max);
                diff + half.ceil() as usize
            }
        };
    Ok(Box::new(ReverbSpec {
        topology,
        decay,
        size,
        predelay,
        damp,
        mod_depth,
        width,
        mix,
        level,
        tail,
        line,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn impulse_produces_a_decorrelated_decaying_tail() {
        for sr in [8000.0, 48000.0] {
            let mut reverb = Reverb::new(sr, 1.0, 0.0);
            let mut out = Vec::new();
            for step in 0..(sr as usize) {
                let x = if step == 0 { 1.0 } else { 0.0 };
                out.push(reverb.process([x, x], 2.0, 0.4, 0.2, 1.0, 0.3));
            }
            assert!(out.iter().all(|f| f[0].is_finite() && f[1].is_finite()));
            let early: f64 = out[..out.len() / 4].iter().map(|f| f[0].abs()).sum();
            let late: f64 = out[out.len() * 3 / 4..].iter().map(|f| f[0].abs()).sum();
            assert!(early > 0.0, "no reverb tail");
            assert!(
                late > 0.0 && late < early,
                "reverb tail did not decay: early={early} late={late}"
            );
            // Stereo decorrelation.
            let diff: f64 = out.iter().map(|f| (f[0] - f[1]).abs()).sum::<f64>();
            assert!(diff > 0.0, "reverb return is mono");
        }
    }

    /// Deterministic pink noise, matching the oscillator's pinking filter.
    struct Pink {
        rng: u64,
        state: [f64; 7],
    }

    impl Pink {
        fn new(seed: u64) -> Self {
            Pink {
                rng: seed,
                state: [0.0; 7],
            }
        }

        fn next(&mut self) -> f64 {
            self.rng = crate::util::splitmix64(self.rng);
            let w = (self.rng >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0;
            let p = &mut self.state;
            p[0] = 0.99886 * p[0] + w * 0.0555179;
            p[1] = 0.99332 * p[1] + w * 0.0750759;
            p[2] = 0.96900 * p[2] + w * 0.1538520;
            p[3] = 0.86650 * p[3] + w * 0.3104856;
            p[4] = 0.55000 * p[4] + w * 0.5329522;
            p[5] = -0.7616 * p[5] - w * 0.0168980;
            let sum = p[0] + p[1] + p[2] + p[3] + p[4] + p[5] + p[6] + w * 0.5362;
            p[6] = w * 0.115926;
            sum * 0.11
        }
    }

    fn wet_unity_ratio(topology: ReverbType) -> f64 {
        let sr = 48000.0;
        let mut state = match topology {
            ReverbType::Fdn => ReverbState::Fdn(Reverb::new(sr, 1.0, 0.0)),
            ReverbType::Dattorro => ReverbState::Dattorro(DattorroReverb::new(sr, 1.0, 0.0)),
        };
        let mut pink = Pink::new(987654321);
        let mut in_sq = 0.0f64;
        let mut out_sq = 0.0f64;
        for step in 0..48000 * 8 {
            let x = pink.next();
            let y = state.process([x, x], 2.0, 0.5, 0.2, 1.0, 1.0);
            if step >= 48000 {
                in_sq += 2.0 * x * x;
                out_sq += y[0] * y[0] + y[1] * y[1];
            }
        }
        (out_sq / in_sq).sqrt()
    }

    #[test]
    fn wet_gain_is_unity_within_tolerance_for_both_topologies() {
        for topology in [ReverbType::Fdn, ReverbType::Dattorro] {
            let ratio = wet_unity_ratio(topology);
            assert!(
                (0.84..=1.19).contains(&ratio),
                "{topology:?} wet ratio {ratio} outside ±1.5 dB"
            );
        }
    }

    #[test]
    fn dattorro_is_stable_at_extreme_rates_and_parameters() {
        for sr in [8.0, 48000.0] {
            for size in [0.25, 1.0, 2.0] {
                for decay in [0.05, 2.0, 30.0] {
                    for mod_depth in [0.0, 1.0] {
                        let mut reverb = DattorroReverb::new(sr, size, 0.05);
                        let mut pink = Pink::new(42);
                        for _step in 0..2000 {
                            let x = pink.next();
                            let y = reverb.process([x, x], decay, 0.7, mod_depth, 1.0, 1.0);
                            assert!(
                                y[0].is_finite() && y[1].is_finite(),
                                "sr={sr} size={size} decay={decay} mod={mod_depth}: {y:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn dattorro_rt60_tracks_the_decay_parameter() {
        fn late_ms(decay: f64) -> f64 {
            let sr = 48000.0;
            let mut reverb = DattorroReverb::new(sr, 1.0, 0.0);
            let mut total = 0.0;
            let mut count = 0usize;
            for step in 0..(sr as usize * 5 / 4) {
                let x = if step == 0 { 1.0 } else { 0.0 };
                let y = reverb.process([x, x], decay, 0.4, 0.2, 1.0, 1.0);
                if step >= sr as usize {
                    total += y[0] * y[0] + y[1] * y[1];
                    count += 1;
                }
            }
            total / count as f64
        }
        // A 2x longer RT60 is ~30 dB louder one second in (mean square ~1000x),
        // definitely not *faster* ("halved").
        let ratio = late_ms(2.0) / late_ms(1.0);
        assert!(
            ratio > 20.0,
            "decay=2s must decay slower than decay=1s, energy ratio {ratio}"
        );
    }

    #[test]
    fn dattorro_table2_taps_fit_their_delay_lines() {
        for &(half, line, offset, _) in DATTORRO_TAPS_L.iter().chain(DATTORRO_TAPS_R.iter()) {
            let max_len = match line {
                0 => DATTORRO_D1[half],
                1 => DATTORRO_AP2[half],
                _ => DATTORRO_D2[half],
            };
            assert!(
                offset < max_len,
                "tap ({half}, {line}, {offset}) exceeds line length {max_len}"
            );
        }
    }

    #[test]
    fn dattorro_mod_modulates_the_decaying_tail() {
        let sr = 48000.0;
        let mut dry_mod = DattorroReverb::new(sr, 1.0, 0.0);
        let mut wet_mod = DattorroReverb::new(sr, 1.0, 0.0);
        let mut max_late_diff = 0.0f64;
        for step in 0..(sr as usize) {
            let x = if step == 0 { 1.0 } else { 0.0 };
            let a = dry_mod.process([x, x], 2.0, 0.4, 0.0, 1.0, 1.0);
            let b = wet_mod.process([x, x], 2.0, 0.4, 1.0, 1.0, 1.0);
            if step >= sr as usize / 2 {
                max_late_diff = max_late_diff.max((a[0] - b[0]).abs());
            }
        }
        assert!(
            max_late_diff > 1e-3,
            "modulated allpass must audibly modulate the decaying tail (diff={max_late_diff})"
        );
    }

    #[test]
    fn reverb_type_parses() {
        assert_eq!(ReverbType::parse("fdn", 1).unwrap(), ReverbType::Fdn);
        assert_eq!(
            ReverbType::parse("dattorro", 1).unwrap(),
            ReverbType::Dattorro
        );
        let err = ReverbType::parse("plate", 3).unwrap_err();
        assert_eq!(err.line, Some(3));
    }

    #[test]
    fn predelay_zero_and_nonzero_work() {
        for predelay in [0.0, 0.05] {
            let mut reverb = Reverb::new(8000.0, 1.0, predelay);
            for step in 0..8000 {
                let x = if step == 0 { 1.0 } else { 0.0 };
                let y = reverb.process([x, x], 1.0, 0.5, 0.0, 1.0, 1.0);
                assert!(y.iter().all(|v| v.is_finite()));
            }
        }
    }
}
