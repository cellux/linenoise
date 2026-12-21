//! Stereo-linked peak compressor with optional external sidechain.

use crate::dsp::{
    collect_params, db_to_lin, lin_to_db, mod_or_default, pop_frame, smoothing_coeff, CompileCtx,
    DspProcessor, DspSpec, Frame, InstanceCtx, ModId, ProcessCtx,
};
use crate::error::{Error, Result};

/// Linear `compress knee` bounds, equivalent to `[1.0 (0db), 10^(24/20)]`.
const KNEE_MIN: f64 = 1.0;
const KNEE_MAX: f64 = 15.848_931_924_611_133; // 10^(24/20)

/// Stereo-linked peak compressor.
#[derive(Debug, Clone)]
pub struct Compress {
    env: f64,
    sc_alpha: f64,
    x_prev: [f64; 2],
    y_prev: [f64; 2],
}

impl Default for Compress {
    fn default() -> Self {
        Compress::new()
    }
}

impl Compress {
    pub fn new() -> Self {
        Compress {
            env: 1.0,
            sc_alpha: 0.0,
            x_prev: [0.0; 2],
            y_prev: [0.0; 2],
        }
    }

    /// Enable a 1-pole high-pass sidechain detector filter at `hpf` Hz.
    pub fn with_sidechain_hpf(mut self, sr: f64, hpf: f64) -> Self {
        self.sc_alpha = if hpf > 0.0 {
            1.0 / (1.0 + std::f64::consts::TAU * hpf / sr)
        } else {
            0.0
        };
        self
    }

    #[allow(clippy::too_many_arguments)]
    pub fn process(
        &mut self,
        input: Frame,
        threshold: f64,
        ratio: f64,
        knee: f64,
        attack_coeff: f64,
        release_coeff: f64,
        level: f64,
        mix: f64,
        sidechain: Option<f64>,
    ) -> Frame {
        // Detector peak, optionally high-pass filtered to keep bass from
        // triggering compression.
        let peak = match sidechain {
            Some(value) => {
                let filtered = if self.sc_alpha > 0.0 {
                    let y = self.sc_alpha * (self.y_prev[0] + value - self.x_prev[0]);
                    self.x_prev[0] = value;
                    self.y_prev[0] = y;
                    y
                } else {
                    value
                };
                filtered.abs().max(1e-12)
            }
            None => {
                if self.sc_alpha > 0.0 {
                    for (channel, &x) in input.iter().enumerate() {
                        let y = self.sc_alpha * (self.y_prev[channel] + x - self.x_prev[channel]);
                        self.x_prev[channel] = x;
                        self.y_prev[channel] = y;
                    }
                    self.y_prev[0].abs().max(self.y_prev[1].abs()).max(1e-12)
                } else {
                    input[0].abs().max(input[1].abs()).max(1e-12)
                }
            }
        };
        let threshold = threshold.clamp(0.0, 1.0);
        let threshold_db = lin_to_db(threshold);
        let knee = if knee.is_finite() {
            knee.clamp(KNEE_MIN, KNEE_MAX)
        } else {
            KNEE_MIN
        };
        let knee_db = lin_to_db(knee).max(0.0);
        let over = lin_to_db(peak) - threshold_db;
        let gain_db = if knee_db == 0.0 || 2.0 * over >= knee_db {
            if over > 0.0 && ratio > 1.0 {
                -over * (1.0 - 1.0 / ratio)
            } else {
                0.0
            }
        } else if 2.0 * over <= -knee_db {
            0.0
        } else if ratio > 1.0 {
            let x = over + 0.5 * knee_db;
            -(1.0 - 1.0 / ratio) * x * x / (2.0 * knee_db)
        } else {
            0.0
        };
        let target = db_to_lin(gain_db);
        let coeff = if target < self.env {
            attack_coeff
        } else {
            release_coeff
        };
        self.env = coeff * self.env + (1.0 - coeff) * target;
        let mix = mix.clamp(0.0, 1.0);
        let wet = [input[0] * self.env * level, input[1] * self.env * level];
        [
            (1.0 - mix) * input[0] + mix * wet[0],
            (1.0 - mix) * input[1] + mix * wet[1],
        ]
    }
}

#[derive(Debug, Clone, Copy)]
struct CompressSpec {
    threshold: ModId,
    ratio: ModId,
    knee: ModId,
    attack_coeff: f64,
    release_coeff: f64,
    level: ModId,
    mix: ModId,
    sc_hpf: f64,
    sidechain: Option<ModId>,
    line: usize,
}

impl DspSpec for CompressSpec {
    fn instantiate(&self, ctx: &InstanceCtx) -> Box<dyn DspProcessor> {
        Box::new(CompressProcessor {
            spec: *self,
            state: Compress::new().with_sidechain_hpf(ctx.sr, self.sc_hpf),
        })
    }
}

struct CompressProcessor {
    spec: CompressSpec,
    state: Compress,
}

impl DspProcessor for CompressProcessor {
    fn process(&mut self, stack: &mut Vec<Frame>, ctx: &ProcessCtx) -> Result<()> {
        let line = self.spec.line;
        let threshold = ctx.eval_mod(self.spec.threshold, line)?;
        let ratio = ctx.eval_mod(self.spec.ratio, line)?.max(1.0);
        let knee = ctx.eval_mod(self.spec.knee, line)?;
        let level = ctx.eval_mod(self.spec.level, line)?.max(0.0);
        let mix = ctx.eval_mod(self.spec.mix, line)?;
        let sidechain = match self.spec.sidechain {
            Some(id) => Some(ctx.eval_mod(id, line)?),
            None => None,
        };
        let input = pop_frame(stack, line)?;
        stack.push(self.state.process(
            input,
            threshold,
            ratio,
            knee,
            self.spec.attack_coeff,
            self.spec.release_coeff,
            level,
            mix,
            sidechain,
        ));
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
            "threshold",
            "ratio",
            "knee",
            "attack",
            "release",
            "level",
            "mix",
            "sc.hpf",
            "sidechain",
        ],
        line,
    )?;
    ctx.require_stack(1, line, "compress")?;
    let threshold = mod_or_default(ctx, &map, "threshold", db_to_lin(-12.0), line, false)?;
    let ratio = mod_or_default(ctx, &map, "ratio", 4.0, line, false)?;
    let knee = mod_or_default(ctx, &map, "knee", 1.0, line, false)?;
    let attack = match map.get("attack") {
        Some(value) => ctx.duration(value, line)?,
        None => 0.01,
    };
    let release = match map.get("release") {
        Some(value) => ctx.duration(value, line)?,
        None => 0.1,
    };
    if attack < 0.0 || release < 0.0 {
        return Err(Error::at(
            line,
            "compressor attack and release must be non-negative",
        ));
    }
    let sr = ctx.sample_rate();
    let attack_coeff = smoothing_coeff(attack, sr);
    let release_coeff = smoothing_coeff(release, sr);
    let level = mod_or_default(ctx, &map, "level", 1.0, line, false)?;
    let mix = mod_or_default(ctx, &map, "mix", 1.0, line, false)?;
    let sc_hpf = match map.get("sc.hpf") {
        Some(value) => ctx.scalar(value, line)?,
        None => 0.0,
    };
    if !(sc_hpf.is_finite() && (0.0..=0.45 * sr).contains(&sc_hpf)) {
        return Err(Error::at(
            line,
            "compress sc.hpf must be within [0, 0.45 * sr] Hz",
        ));
    }
    let sidechain = match map.get("sidechain") {
        Some(value) => Some(ctx.mod_signal(value, line, false)?),
        None => None,
    };
    Ok(Box::new(CompressSpec {
        threshold,
        ratio,
        knee,
        attack_coeff,
        release_coeff,
        level,
        mix,
        sc_hpf,
        sidechain,
        line,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compressor_reduces_loud_signals() {
        let mut c = Compress::new();
        let attack = smoothing_coeff(0.001, 48000.0);
        for _ in 0..2000 {
            let _ = c.process([1.0, 1.0], db_to_lin(-20.0), 8.0, 1.0, attack, attack, 1.0, 1.0, None);
        }
        let y = c.process([1.0, 1.0], db_to_lin(-20.0), 8.0, 1.0, attack, attack, 1.0, 1.0, None);
        assert!(y[0] < 0.5, "compressor did not reduce: {}", y[0]);
    }

    #[test]
    fn mix_zero_is_exact_dry_bypass() {
        let mut c = Compress::new();
        let attack = smoothing_coeff(0.001, 48000.0);
        for step in 0..500 {
            let x = (step as f64 * 0.1).sin();
            let y = c.process([x, -x], db_to_lin(-20.0), 8.0, 1.0, attack, attack, 1.0, 0.0, None);
            assert_eq!(y, [x, -x]);
        }
    }

    #[test]
    fn soft_knee_changes_gain_below_threshold() {
        let attack = smoothing_coeff(0.001, 48000.0);
        let mut hard = Compress::new();
        let mut soft = Compress::new();
        let input = db_to_lin(-15.0);
        for _ in 0..4000 {
            let _ = hard.process(
                [input, input],
                db_to_lin(-12.0),
                8.0,
                1.0,
                attack,
                attack,
                1.0,
                1.0,
                None,
            );
            let _ = soft.process(
                [input, input],
                db_to_lin(-12.0),
                8.0,
                db_to_lin(12.0),
                attack,
                attack,
                1.0,
                1.0,
                None,
            );
        }
        let h = hard.process(
            [input, input],
            db_to_lin(-12.0),
            8.0,
            1.0,
            attack,
            attack,
            1.0,
            1.0,
            None,
        );
        let s = soft.process(
            [input, input],
            db_to_lin(-12.0),
            8.0,
            db_to_lin(12.0),
            attack,
            attack,
            1.0,
            1.0,
            None,
        );
        assert!(s[0] < h[0], "soft knee did not reduce: {s:?} vs {h:?}");
    }

    #[test]
    fn sidechain_hpf_ignores_low_frequency_triggering() {
        let attack = smoothing_coeff(0.0001, 48000.0);
        let mut flat = Compress::new();
        let mut filtered = Compress::new().with_sidechain_hpf(48000.0, 500.0);
        let sr = 48000.0;
        let mut flat_energy = 0.0;
        let mut filtered_energy = 0.0;
        for step in 0..48000 {
            let x = (std::f64::consts::TAU * step as f64 * 40.0 / sr).sin();
            let a = flat.process([x, x], db_to_lin(-30.0), 8.0, 1.0, attack, attack, 1.0, 1.0, None)[0];
            let b = filtered.process([x, x], db_to_lin(-30.0), 8.0, 1.0, attack, attack, 1.0, 1.0, None)[0];
            if step > 4800 {
                flat_energy += a * a;
                filtered_energy += b * b;
            }
        }
        assert!(
            filtered_energy > flat_energy,
            "hpf did not prevent bass compression: {filtered_energy} vs {flat_energy}"
        );
    }

    #[test]
    fn knee_zero_and_one_are_the_same_hard_knee() {
        let attack = smoothing_coeff(0.0001, 48000.0);
        let input = db_to_lin(-6.0);
        let run = |knee: f64| {
            let mut c = Compress::new();
            for _ in 0..2000 {
                let _ = c.process([input, input], db_to_lin(-12.0), 8.0, knee, attack, attack, 1.0, 1.0, None);
            }
            c.process([input, input], db_to_lin(-12.0), 8.0, knee, attack, attack, 1.0, 1.0, None)
        };
        assert_eq!(run(0.0), run(1.0));
    }
}
