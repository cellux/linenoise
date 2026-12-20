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

    #[inline]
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
        let base = read.floor() as usize;
        let frac = read - base as f64;
        let a = self.buf[base % capacity];
        let b = self.buf[(base + 1) % capacity];
        a + (b - a) * frac
    }

    #[inline]
    fn write(&mut self, sample: f64) {
        let capacity = self.buf.len();
        self.buf[self.write] = sample;
        self.write = (self.write + 1) % capacity;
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
        for index in 0..8 {
            let g = 10f64.powf(-3.0 * (self.base[index] / self.sr) / decay);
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
        let wet_l = 0.25 * (d[0] + d[2] - d[4] - d[6]);
        let wet_r = 0.25 * (d[1] - d[3] + d[5] - d[7]);
        let m = 0.5 * (wet_l + wet_r);
        let s = 0.5 * (wet_l - wet_r) * width;
        let wet = [m + s, m - s];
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
    decay: ModId,
    size: f64,
    predelay: f64,
    damp: ModId,
    mod_depth: ModId,
    width: ModId,
    mix: ModId,
    tail: usize,
    line: usize,
}

impl DspSpec for ReverbSpec {
    fn tail_delay_samples(&self) -> usize {
        self.tail
    }

    fn instantiate(&self, ctx: &InstanceCtx) -> Box<dyn DspProcessor> {
        Box::new(ReverbProcessor {
            spec: *self,
            state: Reverb::new(ctx.sr, self.size, self.predelay),
        })
    }
}

struct ReverbProcessor {
    spec: ReverbSpec,
    state: Reverb,
}

impl DspProcessor for ReverbProcessor {
    fn process(&mut self, stack: &mut Vec<Frame>, ctx: &ProcessCtx) -> Result<()> {
        let line = self.spec.line;
        let decay = ctx.eval_mod(self.spec.decay, line)?;
        let damp = ctx.eval_mod(self.spec.damp, line)?;
        let mod_depth = ctx.eval_mod(self.spec.mod_depth, line)?;
        let width = ctx.eval_mod(self.spec.width, line)?;
        let mix = ctx.eval_mod(self.spec.mix, line)?;
        let input = pop_frame(stack, line)?;
        stack.push(
            self.state
                .process(input, decay, damp, mod_depth, width, mix),
        );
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
        &["decay", "size", "predelay", "damp", "mod", "width", "mix"],
        line,
    )?;
    ctx.require_stack(1, line, "reverb")?;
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
    let sr = ctx.sample_rate();
    let predelay_samples = (predelay * sr).round() as usize;
    let max_tank = TANK_MS
        .iter()
        .map(|ms| (ms * 0.001 * sr * size).max(1.0).ceil() as usize)
        .max()
        .unwrap_or(0);
    let tail = predelay_samples + max_tank;
    Ok(Box::new(ReverbSpec {
        decay,
        size,
        predelay,
        damp,
        mod_depth,
        width,
        mix,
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
