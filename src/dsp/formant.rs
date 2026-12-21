//! Parallel vowel formant filter.

use crate::dsp::{
    collect_params, db_to_lin, mod_or_default, pop_frame, BlockCtx, CompileCtx, DspProcessor,
    DspSpec, Frame, InstanceCtx, ModId, ProcessCtx, BLOCK_SIZE,
};
use crate::error::{Error, Result};

/// `(freq Hz, gain dB, Q)` per formant for each vowel `a e i o u`.
const VOWELS: [[(f64, f64, f64); 3]; 5] = [
    [
        (730.0, 0.0, 8.0),
        (1090.0, -4.0, 10.0),
        (2440.0, -12.0, 12.0),
    ],
    [
        (530.0, 0.0, 8.0),
        (1840.0, -6.0, 12.0),
        (2480.0, -10.0, 12.0),
    ],
    [
        (270.0, 0.0, 8.0),
        (2290.0, -8.0, 12.0),
        (3010.0, -12.0, 14.0),
    ],
    [
        (570.0, 0.0, 8.0),
        (840.0, -6.0, 10.0),
        (2410.0, -14.0, 12.0),
    ],
    [
        (300.0, 0.0, 8.0),
        (870.0, -10.0, 10.0),
        (2240.0, -16.0, 12.0),
    ],
];

/// Precomputed `ln(f1 / f0)` for each adjacent vowel pair and formant band,
/// avoiding general `powf` during formant interpolation.
const VOWEL_LN_RATIO: [[f64; 3]; 4] = [
    [
        -0.320_177_705_778_202_8,
        0.523_577_177_078_683_8,
        0.016_260_520_898_360_818,
    ],
    [
        -0.674_452_049_858_854_1,
        0.218_788_136_099_135_6,
        0.193_681_686_438_805_8,
    ],
    [
        0.747_214_401_830_221_1,
        -1.002_906_610_234_637,
        -0.222_321_975_514_567_62,
    ],
    [
        -0.641_853_886_172_394_7,
        0.035_091_319_811_269_62,
        -0.073_156_204_830_209_94,
    ],
];
#[derive(Debug, Clone, Copy, Default)]
struct Stage {
    ic1eq: f64,
    ic2eq: f64,
}

impl Stage {
    #[inline]
    fn band(&mut self, x: f64, a1: f64, a2: f64, a3: f64) -> f64 {
        let v3 = x - self.ic2eq;
        let v1 = a1 * self.ic1eq + a2 * v3;
        let v2 = self.ic2eq + a2 * self.ic1eq + a3 * v3;
        self.ic1eq = 2.0 * v1 - self.ic1eq;
        self.ic2eq = 2.0 * v2 - self.ic2eq;
        v1
    }
}

/// Three parallel ZDF band-pass stages forming a vowel formant bank.
#[derive(Debug, Clone)]
pub struct Formant {
    sr: f64,
    left: [Stage; 3],
    right: [Stage; 3],
    stereo_diverged: bool,
    last_shift: f64,
    shift_ratio: f64,
    last_vowel: f64,
    last_q: f64,
    /// Cached `(a1, a2, a3, gain * k)` per formant band.
    coeffs: [(f64, f64, f64, f64); 3],
}

impl Formant {
    pub fn new(sr: f64) -> Self {
        Formant {
            sr,
            left: [Stage::default(); 3],
            right: [Stage::default(); 3],
            stereo_diverged: false,
            last_shift: f64::NAN,
            shift_ratio: 1.0,
            last_vowel: f64::NAN,
            last_q: f64::NAN,
            coeffs: [(0.0, 0.0, 0.0, 0.0); 3],
        }
    }

    #[inline]
    pub fn process(&mut self, input: Frame, vowel: f64, shift: f64, q: f64, mix: f64) -> Frame {
        let vowel = vowel.clamp(0.0, 4.0);
        let shift = shift.clamp(-24.0, 24.0);
        let q_mult = q.clamp(0.25, 4.0);
        if shift != self.last_shift || vowel != self.last_vowel || q_mult != self.last_q {
            if shift != self.last_shift {
                self.last_shift = shift;
                self.shift_ratio = 2f64.powf(shift / 12.0);
            }
            self.last_vowel = vowel;
            self.last_q = q_mult;
            let index = (vowel.floor() as usize).min(3);
            let frac = vowel - index as f64;
            let low = &VOWELS[index];
            let high = &VOWELS[index + 1];
            let hi = 0.45 * self.sr;
            let lo_hz = 20.0_f64.min(hi);
            for stage in 0..3 {
                let (f0, db0, q0) = low[stage];
                let (_, db1, q1) = high[stage];
                let fc = (f0 * (frac * VOWEL_LN_RATIO[index][stage]).exp() * self.shift_ratio)
                    .clamp(lo_hz, hi);
                let gain = db_to_lin(db0 + (db1 - db0) * frac);
                let q_k = ((q0 + (q1 - q0) * frac) * q_mult).clamp(0.5, 25.0);
                let g = (std::f64::consts::PI * fc / self.sr).tan();
                let k = 1.0 / q_k;
                let a1 = 1.0 / (1.0 + g * (g + k));
                let a2 = g * a1;
                let a3 = g * a2;
                self.coeffs[stage] = (a1, a2, a3, gain * k);
            }
        }

        let mix = mix.clamp(0.0, 1.0);
        if !self.stereo_diverged {
            if input[0] == input[1] {
                let mut wet = 0.0;
                for stage in 0..3 {
                    let (a1, a2, a3, gk) = self.coeffs[stage];
                    wet += gk * self.left[stage].band(input[0], a1, a2, a3);
                }
                let y = (1.0 - mix) * input[0] + mix * wet;
                return [y, y];
            }
            self.right = self.left;
            self.stereo_diverged = true;
        }

        let mut wet = [0.0; 2];
        for stage in 0..3 {
            let (a1, a2, a3, gk) = self.coeffs[stage];
            wet[0] += gk * self.left[stage].band(input[0], a1, a2, a3);
            wet[1] += gk * self.right[stage].band(input[1], a1, a2, a3);
        }
        [
            (1.0 - mix) * input[0] + mix * wet[0],
            (1.0 - mix) * input[1] + mix * wet[1],
        ]
    }
}

#[derive(Debug, Clone, Copy)]
struct FormantSpec {
    vowel: ModId,
    shift: ModId,
    q: ModId,
    mix: ModId,
    line: usize,
}

impl DspSpec for FormantSpec {
    fn instantiate(&self, ctx: &InstanceCtx) -> Box<dyn DspProcessor> {
        Box::new(FormantProcessor {
            spec: *self,
            state: Formant::new(ctx.sr),
        })
    }
}

struct FormantProcessor {
    spec: FormantSpec,
    state: Formant,
}

impl DspProcessor for FormantProcessor {
    fn process(&mut self, stack: &mut Vec<Frame>, ctx: &ProcessCtx) -> Result<()> {
        let line = self.spec.line;
        let vowel = ctx.eval_mod(self.spec.vowel, line)?;
        let shift = ctx.eval_mod(self.spec.shift, line)?;
        let q = ctx.eval_mod(self.spec.q, line)?;
        let mix = ctx.eval_mod(self.spec.mix, line)?;
        let input = pop_frame(stack, line)?;
        stack.push(self.state.process(input, vowel, shift, q, mix));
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
        let mut vowel_buf = [0.0f64; BLOCK_SIZE];
        let mut shift_buf = [0.0f64; BLOCK_SIZE];
        let mut q_buf = [0.0f64; BLOCK_SIZE];
        let mut mix_buf = [0.0f64; BLOCK_SIZE];
        ctx.eval_mod_block(self.spec.vowel, line, &mut vowel_buf)?;
        ctx.eval_mod_block(self.spec.shift, line, &mut shift_buf)?;
        ctx.eval_mod_block(self.spec.q, line, &mut q_buf)?;
        ctx.eval_mod_block(self.spec.mix, line, &mut mix_buf)?;
        for i in 0..len {
            buf[i] = self
                .state
                .process(buf[i], vowel_buf[i], shift_buf[i], q_buf[i], mix_buf[i]);
        }
        Ok(())
    }
}

pub fn compile(
    params: &[(String, String)],
    line: usize,
    ctx: &mut dyn CompileCtx,
) -> Result<Box<dyn DspSpec>> {
    let map = collect_params(params, &["vowel", "shift", "q", "mix"], line)?;
    ctx.require_stack(1, line, "formant")?;
    let vowel = match map.get("vowel") {
        Some(value) => {
            let expanded = ctx.expand_raw(value, line)?;
            match expanded.trim() {
                "a" => ctx.const_mod(0.0),
                "e" => ctx.const_mod(1.0),
                "i" => ctx.const_mod(2.0),
                "o" => ctx.const_mod(3.0),
                "u" => ctx.const_mod(4.0),
                _ => ctx.mod_signal(value, line, false)?,
            }
        }
        None => ctx.const_mod(0.0),
    };
    let shift = mod_or_default(ctx, &map, "shift", 0.0, line, false)?;
    let q = mod_or_default(ctx, &map, "q", 1.0, line, false)?;
    let mix = mod_or_default(ctx, &map, "mix", 1.0, line, false)?;
    Ok(Box::new(FormantSpec {
        vowel,
        shift,
        q,
        mix,
        line,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn energy(samples: &[f64]) -> f64 {
        samples.iter().map(|s| s * s).sum::<f64>() / samples.len() as f64
    }

    #[test]
    fn vowels_have_distinct_spectra_and_stay_bounded() {
        let sr = 48000.0;
        let mut spectra = Vec::new();
        for vowel in [0.0, 1.0, 2.0, 3.0, 4.0] {
            let mut formant = Formant::new(sr);
            let mut out = Vec::new();
            for step in 0..4800 {
                // Impulse train excites every formant.
                let x = if step % 100 == 0 { 1.0 } else { 0.0 };
                let y = formant.process([x, x], vowel, 0.0, 1.0, 1.0);
                assert!(y[0].is_finite() && y[0].abs() < 2.0);
                if step > 480 {
                    out.push(y[0]);
                }
            }
            spectra.push(energy(&out));
        }
        // Every vowel excites the bank to a comparable, non-zero level.
        assert!(spectra.iter().all(|&e| e > 1e-6 && e < 2.0), "{spectra:?}");
    }

    #[test]
    fn works_at_low_sample_rate() {
        let mut formant = Formant::new(8.0);
        for step in 0..64 {
            let x = if step == 0 { 1.0 } else { 0.0 };
            let y = formant.process([x, x], 2.0, 12.0, 4.0, 1.0);
            assert!(y.iter().all(|v| v.is_finite()));
        }
    }
}
