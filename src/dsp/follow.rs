//! Stereo-linked peak envelope follower.

use crate::dsp::{
    collect_params, pop_frame, smoothing_coeff, CompileCtx, DspProcessor, DspSpec, Frame,
    InstanceCtx, ProcessCtx,
};
use crate::error::{Error, Result};

/// Stereo-linked peak envelope follower.
#[derive(Debug, Clone)]
pub struct Follow {
    attack_coeff: f64,
    release_coeff: f64,
    env: f64,
}

impl Follow {
    pub fn new(attack: f64, release: f64, sr: f64) -> Self {
        Follow {
            attack_coeff: smoothing_coeff(attack, sr),
            release_coeff: smoothing_coeff(release, sr),
            env: 0.0,
        }
    }

    pub fn process(&mut self, input: Frame) -> Frame {
        let peak = input[0].abs().max(input[1].abs());
        let c = if peak > self.env {
            self.attack_coeff
        } else {
            self.release_coeff
        };
        self.env = c * self.env + (1.0 - c) * peak;
        [self.env, self.env]
    }
}

#[derive(Debug, Clone, Copy)]
struct FollowSpec {
    attack: f64,
    release: f64,
    line: usize,
}

impl DspSpec for FollowSpec {
    fn instantiate(&self, ctx: &InstanceCtx) -> Box<dyn DspProcessor> {
        Box::new(FollowProcessor {
            line: self.line,
            state: Follow::new(self.attack, self.release, ctx.sr),
        })
    }
}

struct FollowProcessor {
    line: usize,
    state: Follow,
}

impl DspProcessor for FollowProcessor {
    fn process(&mut self, stack: &mut Vec<Frame>, _ctx: &ProcessCtx) -> Result<()> {
        let input = pop_frame(stack, self.line)?;
        stack.push(self.state.process(input));
        Ok(())
    }
}

pub fn compile(
    params: &[(String, String)],
    line: usize,
    ctx: &mut dyn CompileCtx,
) -> Result<Box<dyn DspSpec>> {
    let map = collect_params(params, &["attack", "release"], line)?;
    ctx.require_stack(1, line, "follow")?;
    let attack = match map.get("attack") {
        Some(value) => ctx.duration(value, line)?,
        None => 0.005,
    };
    let release = match map.get("release") {
        Some(value) => ctx.duration(value, line)?,
        None => 0.1,
    };
    if !(attack.is_finite() && attack >= 0.0) {
        return Err(Error::at(
            line,
            "follow attack must be a non-negative duration",
        ));
    }
    if !(release.is_finite() && release >= 0.0) {
        return Err(Error::at(
            line,
            "follow release must be a non-negative duration",
        ));
    }
    Ok(Box::new(FollowSpec {
        attack,
        release,
        line,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follow_tracks_peak_and_stays_non_negative() {
        let mut follow = Follow::new(0.001, 0.05, 48000.0);
        let mut env = 0.0;
        for _ in 0..480 {
            env = follow.process([0.8, -0.6])[0];
        }
        assert!(env > 0.0 && env <= 0.8001);
        let peak = env;
        let mut decayed = env;
        for _ in 0..48 {
            decayed = follow.process([0.0, 0.0])[0];
            assert!(decayed >= 0.0);
        }
        assert!(decayed > 0.0 && decayed < peak);
    }
}
