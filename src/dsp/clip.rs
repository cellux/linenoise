//! Zero-latency soft clipper.

use crate::dsp::{
    collect_params, mod_or_default, pop_frame, CompileCtx, DspProcessor, DspSpec, Frame,
    InstanceCtx, ModId, ProcessCtx,
};
use crate::error::Result;

/// Linear `clip ceiling`/`drive` bounds (`[-24db, 0db]` and `[-12db, +24db]`).
const CEIL_MIN: f64 = 0.063_095_734_448_019_33; // 10^(-24/20)
const DRIVE_MIN: f64 = 0.251_188_643_150_958; // 10^(-12/20)
const DRIVE_MAX: f64 = 15.848_931_924_611_133; // 10^(24/20)

/// C1-continuous soft clipper with a hard ceiling.
#[derive(Debug, Clone, Copy)]
pub struct Clip;

impl Clip {
    pub fn process(&self, input: Frame, ceiling: f64, drive: f64, knee: f64) -> Frame {
        let ceil = if ceiling.is_finite() {
            ceiling.clamp(CEIL_MIN, 1.0)
        } else {
            CEIL_MIN
        };
        let gain = if drive.is_finite() {
            drive.clamp(DRIVE_MIN, DRIVE_MAX)
        } else {
            DRIVE_MIN
        };
        let knee = if knee.is_finite() {
            knee.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let thresh = ceil * (1.0 - knee);
        let mut out = [0.0; 2];
        for channel in 0..2 {
            let x = input[channel] * gain;
            let ax = x.abs();
            let sign = x.signum();
            let y = if ax <= thresh {
                x
            } else if knee < 1e-6 {
                sign * ceil
            } else {
                let excess = (ax - thresh) / (ceil - thresh);
                sign * (thresh + (ceil - thresh) * excess.tanh())
            };
            out[channel] = y.clamp(-ceil, ceil);
        }
        out
    }
}

#[derive(Debug, Clone, Copy)]
struct ClipSpec {
    ceiling: ModId,
    drive: ModId,
    knee: ModId,
    line: usize,
}

impl DspSpec for ClipSpec {
    fn instantiate(&self, _ctx: &InstanceCtx) -> Box<dyn DspProcessor> {
        Box::new(ClipProcessor { spec: *self })
    }
}

struct ClipProcessor {
    spec: ClipSpec,
}

impl DspProcessor for ClipProcessor {
    fn process(&mut self, stack: &mut Vec<Frame>, ctx: &ProcessCtx) -> Result<()> {
        let line = self.spec.line;
        let ceiling = ctx.eval_mod(self.spec.ceiling, line)?;
        let drive = ctx.eval_mod(self.spec.drive, line)?;
        let knee = ctx.eval_mod(self.spec.knee, line)?;
        let input = pop_frame(stack, line)?;
        stack.push(Clip.process(input, ceiling, drive, knee));
        Ok(())
    }
}

pub fn compile(
    params: &[(String, String)],
    line: usize,
    ctx: &mut dyn CompileCtx,
) -> Result<Box<dyn DspSpec>> {
    let map = collect_params(params, &["ceiling", "drive", "knee"], line)?;
    ctx.require_stack(1, line, "clip")?;
    let ceiling = mod_or_default(ctx, &map, "ceiling", 1.0, line, false)?;
    let drive = mod_or_default(ctx, &map, "drive", 1.0, line, false)?;
    let knee = mod_or_default(ctx, &map, "knee", 0.2, line, false)?;
    Ok(Box::new(ClipSpec {
        ceiling,
        drive,
        knee,
        line,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn below_knee_is_identity_and_hot_input_is_bounded() {
        let clip = Clip;
        for x in [-0.79, -0.1, 0.0, 0.3, 0.79] {
            let y = clip.process([x, x], 1.0, 1.0, 0.2);
            assert!((y[0] - x).abs() < 1e-12, "identity below knee: {x}");
        }
        for x in [-100.0, -3.0, 3.0, 100.0] {
            for knee in [0.0, 0.2, 1.0] {
                let y = clip.process([x, x], 1.0, 1.0, knee);
                assert!(y[0].abs() <= 1.0, "not bounded: {y:?}");
            }
        }
    }

    #[test]
    fn hard_knee_clips_at_the_ceiling() {
        let clip = Clip;
        let y = clip.process([2.0, -2.0], 1.0, 1.0, 0.0);
        assert!((y[0] - 1.0).abs() < 1e-12 && (y[1] + 1.0).abs() < 1e-12);
    }

    #[test]
    fn direct_out_of_range_controls_clamp_without_nan() {
        let clip = Clip;
        for (ceiling, drive, knee) in [
            (0.0, 0.0, 0.2),
            (-1.0, -1.0, -1.0),
            (f64::NAN, 1e9, 2.0),
            (1e9, f64::NAN, f64::NAN),
        ] {
            let y = clip.process([0.7, -0.7], ceiling, drive, knee);
            assert!(y[0].is_finite() && y[1].is_finite(), "{ceiling}/{drive}/{knee}: {y:?}");
        }
    }
}
