//! Waveshaping distortion with a post-shaper 1-pole low-pass.

use crate::dsp::{
    collect_params, mod_or_default, pop_frame, BlockCtx, CompileCtx, DspProcessor, DspSpec, Frame,
    InstanceCtx, ModId, ProcessCtx, BLOCK_SIZE,
};
use crate::error::{Error, Result};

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
    stereo_diverged: bool,
    last_drive: f64,
    drive_a: f64,
    inv_tanh_a: f64,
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
            stereo_diverged: false,
            last_drive: 0.0,
            drive_a: 0.0,
            inv_tanh_a: 0.0,
            last_cutoff: -1.0,
            alpha: 0.0,
            lp: [0.0; 2],
            dc_in: [0.0; 2],
            dc_out: [0.0; 2],
        }
    }

    #[inline(always)]
    fn process_channel(
        &mut self,
        channel: usize,
        x: f64,
        typ: DistortType,
        d: f64,
        blend: f64,
        level: f64,
    ) -> f64 {
        let a = self.drive_a;
        let inv_tanh_a = self.inv_tanh_a;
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
            let dc = y - self.dc_in[channel] + self.dc_r * self.dc_out[channel];
            self.dc_in[channel] = y;
            self.dc_out[channel] = dc;
            // Blend smoothly from bypass at `d = 0` to full DC blocking by
            // `d = 0.05` so `asym` stays continuous across `drive = 0`.
            y += blend * (dc - y);
        }
        self.lp[channel] += self.alpha * (y - self.lp[channel]);
        self.lp[channel] * level
    }

    #[inline]
    pub fn process(
        &mut self,
        input: Frame,
        typ: DistortType,
        drive: f64,
        cutoff: f64,
        level: f64,
    ) -> Frame {
        let d = drive.clamp(0.0, 1.0);
        if d != self.last_drive {
            let a = 20.0 * d;
            self.last_drive = d;
            self.drive_a = a;
            self.inv_tanh_a = if a < 1e-6 { 0.0 } else { 1.0 / a.tanh() };
        }
        if cutoff != self.last_cutoff {
            self.last_cutoff = cutoff;
            self.alpha = 1.0 - (-std::f64::consts::TAU * cutoff / self.sr).exp();
        }
        let blend = (d * 20.0).min(1.0);

        if !self.stereo_diverged {
            if input[0] == input[1] {
                let y = self.process_channel(0, input[0], typ, d, blend, level);
                return [y, y];
            }
            self.lp[1] = self.lp[0];
            self.dc_in[1] = self.dc_in[0];
            self.dc_out[1] = self.dc_out[0];
            self.stereo_diverged = true;
        }
        [
            self.process_channel(0, input[0], typ, d, blend, level),
            self.process_channel(1, input[1], typ, d, blend, level),
        ]
    }
}

#[derive(Debug, Clone, Copy)]
struct DistortSpec {
    typ: DistortType,
    drive: ModId,
    cutoff: ModId,
    level: ModId,
    line: usize,
}

impl DspSpec for DistortSpec {
    fn instantiate(&self, ctx: &InstanceCtx) -> Box<dyn DspProcessor> {
        Box::new(DistortProcessor {
            spec: *self,
            state: Distort::new(ctx.sr),
        })
    }
}

struct DistortProcessor {
    spec: DistortSpec,
    state: Distort,
}

impl DspProcessor for DistortProcessor {
    fn process(&mut self, stack: &mut Vec<Frame>, ctx: &ProcessCtx) -> Result<()> {
        let line = self.spec.line;
        let drive = ctx.eval_mod(self.spec.drive, line)?;
        let cutoff = ctx
            .eval_mod(self.spec.cutoff, line)?
            .clamp(20.0, 0.45 * ctx.sample_rate());
        let level = ctx.eval_mod(self.spec.level, line)?.max(0.0);
        let input = pop_frame(stack, line)?;
        stack.push(
            self.state
                .process(input, self.spec.typ, drive, cutoff, level),
        );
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

        if let (Some(drive), Some(cutoff), Some(level)) = (
            ctx.const_mod(self.spec.drive),
            ctx.const_mod(self.spec.cutoff),
            ctx.const_mod(self.spec.level),
        ) {
            let cutoff = cutoff.clamp(20.0, hi);
            let level = level.max(0.0);
            for frame in &mut buf[..len] {
                *frame = self
                    .state
                    .process(*frame, self.spec.typ, drive, cutoff, level);
            }
            return Ok(());
        }

        let mut drive_buf = [0.0f64; BLOCK_SIZE];
        let mut cutoff_buf = [0.0f64; BLOCK_SIZE];
        let mut level_buf = [0.0f64; BLOCK_SIZE];
        ctx.eval_mod_block(self.spec.drive, line, &mut drive_buf)?;
        ctx.eval_mod_block(self.spec.cutoff, line, &mut cutoff_buf)?;
        ctx.eval_mod_block(self.spec.level, line, &mut level_buf)?;
        for i in 0..len {
            let cutoff = cutoff_buf[i].clamp(20.0, hi);
            let level = level_buf[i].max(0.0);
            buf[i] = self
                .state
                .process(buf[i], self.spec.typ, drive_buf[i], cutoff, level);
        }
        Ok(())
    }
}

pub fn compile(
    params: &[(String, String)],
    line: usize,
    ctx: &mut dyn CompileCtx,
) -> Result<Box<dyn DspSpec>> {
    let map = collect_params(params, &["type", "drive", "cutoff", "level"], line)?;
    ctx.require_stack(1, line, "distort")?;
    let typ = match map.get("type") {
        Some(value) => {
            let expanded = ctx.expand_plain(value, line)?;
            DistortType::parse(&expanded)
                .ok_or_else(|| Error::at(line, format!("unknown distortion type '{}'", expanded)))?
        }
        None => DistortType::Soft,
    };
    let drive = mod_or_default(ctx, &map, "drive", 0.0, line, false)?;
    let cutoff = mod_or_default(ctx, &map, "cutoff", 20000.0, line, false)?;
    let level = mod_or_default(ctx, &map, "level", 1.0, line, false)?;
    Ok(Box::new(DistortSpec {
        typ,
        drive,
        cutoff,
        level,
        line,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distort_is_continuous_and_bounded() {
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
}
