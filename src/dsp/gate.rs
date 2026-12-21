//! Stereo-linked noise gate / downward expander.

use crate::dsp::{
    collect_params, db_to_lin, lin_to_db, mod_or_default, pop_frame, smoothing_coeff, CompileCtx,
    DspProcessor, DspSpec, Frame, InstanceCtx, ModId, ProcessCtx,
};
use crate::error::{Error, Result};

/// Stereo-linked peak gate with hold and optional external sidechain.
#[derive(Debug, Clone)]
pub struct Gate {
    env: f64,
    hold_counter: f64,
}

impl Default for Gate {
    fn default() -> Self {
        Gate::new()
    }
}

impl Gate {
    pub fn new() -> Self {
        Gate {
            env: 0.0,
            hold_counter: 0.0,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn process(
        &mut self,
        input: Frame,
        threshold: f64,
        range: f64,
        ratio: f64,
        attack_coeff: f64,
        release_coeff: f64,
        hold_samples: f64,
        sidechain: Option<f64>,
    ) -> Frame {
        let peak = match sidechain {
            Some(value) => value.abs(),
            None => input[0].abs().max(input[1].abs()),
        };
        let threshold = if threshold.is_finite() {
            threshold.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let range = if range.is_finite() {
            range.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let target = if peak >= threshold {
            self.hold_counter = hold_samples;
            1.0
        } else if self.hold_counter > 0.0 {
            self.hold_counter -= 1.0;
            1.0
        } else {
            let under = lin_to_db(threshold) - lin_to_db(peak);
            db_to_lin(-(ratio - 1.0) * under).clamp(range, 1.0)
        };
        let coeff = if target > self.env {
            attack_coeff
        } else {
            release_coeff
        };
        self.env = coeff * self.env + (1.0 - coeff) * target;
        [input[0] * self.env, input[1] * self.env]
    }
}

#[derive(Debug, Clone, Copy)]
struct GateSpec {
    threshold: ModId,
    range: ModId,
    ratio: ModId,
    attack_coeff: f64,
    release_coeff: f64,
    hold_samples: f64,
    sidechain: Option<ModId>,
    line: usize,
}

impl DspSpec for GateSpec {
    fn instantiate(&self, _ctx: &InstanceCtx) -> Box<dyn DspProcessor> {
        Box::new(GateProcessor {
            spec: *self,
            state: Gate::new(),
        })
    }
}

struct GateProcessor {
    spec: GateSpec,
    state: Gate,
}

impl DspProcessor for GateProcessor {
    fn process(&mut self, stack: &mut Vec<Frame>, ctx: &ProcessCtx) -> Result<()> {
        let line = self.spec.line;
        let threshold = ctx.eval_mod(self.spec.threshold, line)?;
        let range = ctx.eval_mod(self.spec.range, line)?;
        let ratio = ctx.eval_mod(self.spec.ratio, line)?.max(1.0);
        let sidechain = match self.spec.sidechain {
            Some(id) => Some(ctx.eval_mod(id, line)?),
            None => None,
        };
        let input = pop_frame(stack, line)?;
        stack.push(self.state.process(
            input,
            threshold,
            range,
            ratio,
            self.spec.attack_coeff,
            self.spec.release_coeff,
            self.spec.hold_samples,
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
            "range",
            "ratio",
            "attack",
            "hold",
            "release",
            "sidechain",
        ],
        line,
    )?;
    ctx.require_stack(1, line, "gate")?;
    let threshold = mod_or_default(ctx, &map, "threshold", db_to_lin(-30.0), line, false)?;
    let range = mod_or_default(ctx, &map, "range", db_to_lin(-60.0), line, false)?;
    let ratio = mod_or_default(ctx, &map, "ratio", 10.0, line, false)?;
    let parse_duration = |key: &str, default: f64| -> Result<f64> {
        let value = match map.get(key) {
            Some(value) => ctx.duration(value, line)?,
            None => default,
        };
        if value.is_finite() && value >= 0.0 {
            Ok(value)
        } else {
            Err(Error::at(
                line,
                format!("gate {} must be a finite non-negative duration", key),
            ))
        }
    };
    let attack = parse_duration("attack", 0.001)?;
    let hold = parse_duration("hold", 0.020)?;
    let release = parse_duration("release", 0.100)?;
    let sr = ctx.sample_rate();
    let sidechain = match map.get("sidechain") {
        Some(value) => Some(ctx.mod_signal(value, line, false)?),
        None => None,
    };
    Ok(Box::new(GateSpec {
        threshold,
        range,
        ratio,
        attack_coeff: smoothing_coeff(attack, sr),
        release_coeff: smoothing_coeff(release, sr),
        hold_samples: (hold * sr).round(),
        sidechain,
        line,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_closed_then_opens_and_closes() {
        let sr = 48000.0;
        let mut gate = Gate::new();
        let attack = smoothing_coeff(0.001, sr);
        let release = smoothing_coeff(0.100, sr);
        // Sample 0 starts from a closed envelope, so even a loud signal does
        // not pass through at full level immediately.
        let first = gate.process([1.0, 1.0], db_to_lin(-30.0), db_to_lin(-60.0), 10.0, attack, release, 0.0, None);
        assert!(
            first[0].abs() < 0.1,
            "gate leaked at sample 0: {}",
            first[0]
        );

        // Sustained loud signal opens it.
        for _ in 0..2000 {
            let _ = gate.process([1.0, 1.0], db_to_lin(-30.0), db_to_lin(-60.0), 10.0, attack, release, 0.0, None);
        }
        let open = gate.process([1.0, 1.0], db_to_lin(-30.0), db_to_lin(-60.0), 10.0, attack, release, 0.0, None);
        assert!(open[0] > 0.9, "gate did not open: {}", open[0]);

        // Quiet signal decays toward the range floor.
        for _ in 0..20000 {
            let _ = gate.process([0.0, 0.0], db_to_lin(-30.0), db_to_lin(-60.0), 10.0, attack, release, 0.0, None);
        }
        let closed = gate.process(
            [0.001, 0.001],
            db_to_lin(-30.0),
            db_to_lin(-60.0),
            10.0,
            attack,
            release,
            0.0,
            None,
        );
        assert!(closed[0].abs() < 0.01, "gate did not close: {}", closed[0]);
    }

    #[test]
    fn hold_keeps_gate_open_and_sidechain_keys_it() {
        let sr = 48000.0;
        let attack = smoothing_coeff(0.0, sr);
        let release = smoothing_coeff(0.0, sr);
        let mut gate = Gate::new();
        // Sidechain hit opens the gate immediately (0 ms attack) and arms a
        // 100-sample hold.
        let hit = gate.process(
            [0.5, 0.5],
            db_to_lin(-20.0),
            db_to_lin(-60.0),
            10.0,
            attack,
            release,
            100.0,
            Some(1.0),
        );
        assert!((hit[0] - 0.5).abs() < 1e-9);
        // For the next 100 quiet-sidechain samples, hold keeps the gate open.
        for step in 0..100 {
            let held = gate.process(
                [0.5, 0.5],
                db_to_lin(-20.0),
                db_to_lin(-60.0),
                10.0,
                attack,
                release,
                100.0,
                Some(0.0),
            );
            assert!((held[0] - 0.5).abs() < 1e-9, "dropped early at step {step}");
        }
        // Once hold expires, the gate closes down to the range floor (-60 dB).
        let closed = gate.process(
            [0.5, 0.5],
            db_to_lin(-20.0),
            db_to_lin(-60.0),
            10.0,
            attack,
            release,
            100.0,
            Some(0.0),
        );
        assert!(
            closed[0].abs() < 0.002,
            "did not close after hold: {closed:?}"
        );
    }

    #[test]
    fn range_zero_silences_and_out_of_range_range_is_safe() {
        let mut gate = Gate::new();
        let attack = smoothing_coeff(0.0, 48000.0);
        let release = smoothing_coeff(0.0, 48000.0);
        for _ in 0..100 {
            let _ = gate.process([0.001, 0.001], 1.0, 0.0, 1000.0, attack, release, 0.0, None);
        }
        let y = gate.process([0.001, 0.001], 1.0, 0.0, 1000.0, attack, release, 0.0, None);
        assert!(y[0].abs() < 1e-9, "range=0 did not silence: {y:?}");
        // Out-of-range `range` clamps instead of panicking.
        let _ = gate.process([0.5, 0.5], db_to_lin(-20.0), 2.0, 10.0, attack, release, 0.0, None);
    }
}
