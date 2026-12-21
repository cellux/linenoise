//! Compiled stack-DSP program representation and per-sample execution engine.

use std::sync::Arc;

use crate::dsp::{
    pop_frame, DspProcessor, DspSpec, Frame, InstanceCtx, ModEval, ModId, ProcessCtx,
};
use crate::error::{Error, Result};
use crate::eval::signal::{ResolvedSignal, SignalTrack, VoiceRefs};
use crate::params::SeqKind;

/// One compiled stack operation.
///
/// Stack manipulation, arithmetic, taps, bus reads, sends, and `gain`/`mix`
/// are built-in VM operations; every synthesis building block (`osc`, `filter`,
/// effects, CV modules) is hidden behind [`DspSpec`].
#[derive(Debug)]
pub(crate) enum DspOp {
    Dup,
    Drop,
    Swap,
    Over,
    Rot,
    Add,
    Sub,
    Mul,
    Mix {
        balance: ModId,
    },
    Gain {
        level: ModId,
    },
    /// `( a -- a )`: scale the top frame and accumulate it into a send bus.
    Send {
        target: usize,
        level: ModId,
    },
    /// Push `taps[id]` (the full stereo frame) onto the stack.
    ReadTap(usize),
    /// Write the top frame to `taps[id]`, optionally popping it.
    WriteTap {
        id: usize,
        pop: bool,
    },
    /// Evaluate `mods[index]` to a scalar and push `[v, v]`.
    PushSignal(ModId),
    /// Push the score-level bus `bus_reads[index]` at the current sample.
    ReadBus(usize),
    /// A compiled synthesis building block.
    Block(Box<dyn DspSpec>),
}

/// A compiled stack node with its source line.
#[derive(Debug)]
pub(crate) struct DspNode {
    pub op: DspOp,
    pub line: usize,
}

/// A block section's nodes plus the unresolved modulatable parameters they
/// reference.
#[derive(Debug, Default)]
pub(crate) struct DspTemplate {
    pub nodes: Vec<DspNode>,
    pub mods: Vec<ResolvedSignal>,
    /// Sequence kind of each registered mod, parallel to `mods`. `SeqKind::Amp`
    /// entries resolve their `&slot` references as amplitudes.
    pub mod_kinds: Vec<SeqKind>,
    /// Number of stereo tap slots owned by this section.
    pub tap_count: usize,
    /// `(feedback_slot, source_slot)` pairs copied at the end of each sample.
    pub feedback_latches: Vec<(usize, usize)>,
    /// Score-level bus names read by `@NAME` lines, indexed by
    /// [`DspOp::ReadBus`].
    pub bus_reads: Vec<String>,
    /// `send to=@NAME` targets, indexed by [`DspOp::Send`].
    pub send_targets: Vec<String>,
    /// Compile-time only: pre-bus `mod` indices whose envelopes contributed to
    /// each tap slot, used for voice-lifetime propagation.
    pub tap_env_sources: Vec<Vec<usize>>,
}

/// Scalar `bus` unison settings.
#[derive(Debug, Clone, Copy)]
pub(crate) struct UnisonParams {
    pub count: usize,
    pub detune: f64,
    pub spread: f64,
    pub phase: f64,
    pub transpose: f64,
}

impl Default for UnisonParams {
    fn default() -> Self {
        UnisonParams {
            count: 1,
            detune: 0.0,
            spread: 0.0,
            phase: 0.0,
            transpose: 0.0,
        }
    }
}

/// A fully compiled block: a per-voice pre-bus section and, for a `bus` block,
/// the command-level post-bus section.
#[derive(Debug)]
pub(crate) struct BlockTemplate {
    pub pre_bus: DspTemplate,
    pub post_bus: DspTemplate,
    pub has_bus: bool,
    pub unison: UnisonParams,
    /// Maximum post-voice tail duration in seconds (default 10 s).
    pub tail: f64,
}

/// One voice's instantiated block program.
#[derive(Debug)]
pub(crate) struct VoiceProgram {
    pub template: Arc<BlockTemplate>,
    pub mods: Vec<SignalTrack>,
    pub voice_index: u64,
}

/// Build fresh per-sample processors for every [`DspOp::Block`] in `nodes`.
pub(crate) fn make_processors(nodes: &[DspNode], ctx: &InstanceCtx) -> Vec<Box<dyn DspProcessor>> {
    nodes
        .iter()
        .filter_map(|node| match &node.op {
            DspOp::Block(spec) => Some(spec.instantiate(ctx)),
            _ => None,
        })
        .collect()
}

/// Sum of the maximum delay lengths across all delay-bearing nodes in `nodes`.
pub(crate) fn max_chain_delay_samples(nodes: &[DspNode]) -> usize {
    nodes
        .iter()
        .map(|node| match &node.op {
            DspOp::Block(spec) => spec.tail_delay_samples(),
            _ => 0,
        })
        .sum()
}

/// Required consecutive quiet samples before a post-bus tail may stop.
pub(crate) fn quiet_window_samples(nodes: &[DspNode], sr: f64) -> usize {
    // One extra sample covers a delay line whose first echo lands exactly
    // `max_chain_delay_samples` after the last audible input.
    ((0.1 * sr).round() as usize).max(max_chain_delay_samples(nodes)) + 1
}

/// Build the fast-path constant table for `mods`: finite constants are stored
/// directly; dynamic tracks (and any non-finite constant) are stored as `NAN`
/// so [`ProcessCtx::eval_mod`] falls back to [`ModEval::eval_mod`].
fn build_const_mods(mods: &[SignalTrack]) -> Vec<f64> {
    mods.iter()
        .map(|track| match track {
            SignalTrack::Const(v) if v.is_finite() => *v,
            _ => f64::NAN,
        })
        .collect()
}

/// Sample-time dynamic evaluator implementing [`ModEval`].
struct SampleEval<'a> {
    sample: usize,
    elapsed: f64,
    score_seconds: f64,
    pattern_seconds: f64,
    refs: &'a VoiceRefs<'a>,
    mods: &'a [SignalTrack],
    taps: &'a [Frame],
}

impl ModEval for SampleEval<'_> {
    #[inline]
    fn eval_mod(&self, id: ModId, line: usize) -> Result<f64> {
        let value = self.mods[id].eval(
            self.sample,
            self.elapsed,
            self.score_seconds,
            self.pattern_seconds,
            self.refs,
            line,
            self.taps,
        )?;
        if !value.is_finite() {
            return Err(Error::at(
                line,
                "signal expression produced a non-finite value",
            ));
        }
        Ok(value)
    }

    #[inline]
    fn voice_pitch(&self, line: usize) -> Result<f64> {
        let pitch = match self.refs.pitch {
            Some(SignalTrack::Const(value)) => *value,
            Some(track) => track.eval(
                self.sample,
                self.elapsed,
                self.score_seconds,
                self.pattern_seconds,
                self.refs,
                line,
                self.taps,
            )?,
            None => return Err(Error::at(line, "filter key tracking needs a voice pitch")),
        };
        let transpose = match self.refs.transpose {
            Some(SignalTrack::Const(value)) => *value,
            Some(track) => track.eval(
                self.sample,
                self.elapsed,
                self.score_seconds,
                self.pattern_seconds,
                self.refs,
                line,
                self.taps,
            )?,
            None => 0.0,
        };
        Ok(pitch + transpose + self.refs.pitch_offset)
    }
}

/// Execute one sample through `nodes`, updating `stack`, `processors`, `taps`,
/// `feedback_latches`, and `sends`, and returning the top output frame.
#[allow(clippy::too_many_arguments)]
fn step_sample(
    nodes: &[DspNode],
    processors: &mut [Box<dyn DspProcessor>],
    mods: &[SignalTrack],
    const_mods: &[f64],
    stack: &mut Vec<Frame>,
    sample: usize,
    elapsed: f64,
    score_seconds: f64,
    pattern_seconds: f64,
    score_start: usize,
    sr: f64,
    refs: &VoiceRefs,
    taps: &mut [Frame],
    feedback_latches: &[(usize, usize)],
    sends: &mut [Vec<Frame>],
    bus_reads: &[&[Frame]],
) -> Result<Frame> {
    let mut proc_idx = 0usize;
    for node in nodes {
        let line = node.line;
        match &node.op {
            DspOp::Dup => {
                let top = *stack
                    .last()
                    .ok_or_else(|| Error::at(line, "stack underflow"))?;
                stack.push(top);
            }
            DspOp::Drop => {
                pop_frame(stack, line)?;
            }
            DspOp::Swap => {
                if stack.len() < 2 {
                    return Err(Error::at(line, "stack underflow"));
                }
                let n = stack.len();
                stack.swap(n - 1, n - 2);
            }
            DspOp::Over => {
                if stack.len() < 2 {
                    return Err(Error::at(line, "stack underflow"));
                }
                let value = stack[stack.len() - 2];
                stack.push(value);
            }
            DspOp::Rot => {
                if stack.len() < 3 {
                    return Err(Error::at(line, "stack underflow"));
                }
                let n = stack.len();
                let a = stack[n - 3];
                stack[n - 3] = stack[n - 2];
                stack[n - 2] = stack[n - 1];
                stack[n - 1] = a;
            }
            DspOp::Add | DspOp::Sub | DspOp::Mul => {
                let b = pop_frame(stack, line)?;
                let a = pop_frame(stack, line)?;
                let out = match node.op {
                    DspOp::Add => [a[0] + b[0], a[1] + b[1]],
                    DspOp::Sub => [a[0] - b[0], a[1] - b[1]],
                    _ => [a[0] * b[0], a[1] * b[1]],
                };
                stack.push(out);
            }
            DspOp::Mix { balance } => {
                let eval = SampleEval {
                    sample,
                    elapsed,
                    score_seconds,
                    pattern_seconds,
                    refs,
                    mods,
                    taps,
                };
                let ctx = ProcessCtx::new(sr, const_mods, &eval);
                let balance = ctx.eval_mod(*balance, line)?.clamp(0.0, 1.0);
                let b = pop_frame(stack, line)?;
                let a = pop_frame(stack, line)?;
                stack.push([
                    (1.0 - balance) * a[0] + balance * b[0],
                    (1.0 - balance) * a[1] + balance * b[1],
                ]);
            }
            DspOp::Gain { level } => {
                let eval = SampleEval {
                    sample,
                    elapsed,
                    score_seconds,
                    pattern_seconds,
                    refs,
                    mods,
                    taps,
                };
                let ctx = ProcessCtx::new(sr, const_mods, &eval);
                let level = ctx.eval_mod(*level, line)?;
                let a = pop_frame(stack, line)?;
                stack.push([a[0] * level, a[1] * level]);
            }
            DspOp::Send { target, level } => {
                let eval = SampleEval {
                    sample,
                    elapsed,
                    score_seconds,
                    pattern_seconds,
                    refs,
                    mods,
                    taps,
                };
                let ctx = ProcessCtx::new(sr, const_mods, &eval);
                let level = ctx.eval_mod(*level, line)?;
                let top = *stack
                    .last()
                    .ok_or_else(|| Error::at(line, "stack underflow"))?;
                if let Some(slot) = sends[*target].get_mut(sample) {
                    slot[0] += top[0] * level;
                    slot[1] += top[1] * level;
                }
            }
            DspOp::ReadTap(id) => {
                let frame = taps.get(*id).copied().unwrap_or([0.0, 0.0]);
                stack.push(frame);
            }
            DspOp::WriteTap { id, pop } => {
                let top = *stack
                    .last()
                    .ok_or_else(|| Error::at(line, "stack underflow"))?;
                if let Some(slot) = taps.get_mut(*id) {
                    *slot = top;
                }
                if *pop {
                    stack.pop();
                }
            }
            DspOp::PushSignal(id) => {
                let eval = SampleEval {
                    sample,
                    elapsed,
                    score_seconds,
                    pattern_seconds,
                    refs,
                    mods,
                    taps,
                };
                let ctx = ProcessCtx::new(sr, const_mods, &eval);
                let value = ctx.eval_mod(*id, line)?;
                stack.push([value, value]);
            }
            DspOp::ReadBus(index) => {
                let frame = bus_reads
                    .get(*index)
                    .and_then(|buffer| buffer.get(score_start + sample))
                    .copied()
                    .unwrap_or([0.0, 0.0]);
                stack.push(frame);
            }
            DspOp::Block(_) => {
                let eval = SampleEval {
                    sample,
                    elapsed,
                    score_seconds,
                    pattern_seconds,
                    refs,
                    mods,
                    taps,
                };
                let ctx = ProcessCtx::new(sr, const_mods, &eval);
                processors[proc_idx].process(stack, &ctx)?;
                proc_idx += 1;
            }
        }
    }
    for &(fb_id, src_id) in feedback_latches {
        if let Some(src) = taps.get(src_id).copied() {
            if let Some(slot) = taps.get_mut(fb_id) {
                *slot = src;
            }
        }
    }
    stack.last().copied().ok_or_else(|| {
        Error::at(
            nodes.first().map(|n| n.line).unwrap_or(0),
            "block produced no signal",
        )
    })
}

/// Execute a voice pre-bus program over `[start, end)` and add the resulting
/// stream into `buffer` (both indexed by pattern-relative sample).
#[allow(clippy::too_many_arguments, clippy::needless_range_loop)]
pub(crate) fn execute_program(
    nodes: &[DspNode],
    processors: &mut [Box<dyn DspProcessor>],
    mods: &[SignalTrack],
    refs: &VoiceRefs,
    buffer: &mut [Frame],
    start: usize,
    end: usize,
    score_start: usize,
    sr: f64,
    out_gain: Frame,
    taps: &mut [Frame],
    feedback_latches: &[(usize, usize)],
    bus_reads: &[&[Frame]],
) -> Result<()> {
    let const_mods = build_const_mods(mods);
    let mut stack: Vec<Frame> = Vec::with_capacity(4);
    let mut sends: Vec<Vec<Frame>> = Vec::new();
    for sample in start..end.min(buffer.len()) {
        let elapsed = (sample - start) as f64 / sr;
        let score_seconds = (score_start + sample) as f64 / sr;
        let pattern_seconds = sample as f64 / sr;
        stack.clear();
        let top = step_sample(
            nodes,
            processors,
            mods,
            &const_mods,
            &mut stack,
            sample,
            elapsed,
            score_seconds,
            pattern_seconds,
            score_start,
            sr,
            refs,
            taps,
            feedback_latches,
            &mut sends,
            bus_reads,
        )?;
        buffer[sample][0] += top[0] * out_gain[0];
        buffer[sample][1] += top[1] * out_gain[1];
    }
    Ok(())
}

/// Run a post-bus program, feeding the command/bus input and silence until the
/// tail goes quiet or `max_end` is reached. Adds into `out` and returns the
/// last sample index that should be kept (at least `active_end`).
#[allow(clippy::too_many_arguments, clippy::needless_range_loop)]
pub(crate) fn execute_post_bus(
    nodes: &[DspNode],
    processors: &mut [Box<dyn DspProcessor>],
    mods: &[SignalTrack],
    refs: &VoiceRefs,
    input: &[Frame],
    out: &mut [Frame],
    active_end: usize,
    max_end: usize,
    quiet_samples: usize,
    score_start: usize,
    sr: f64,
    taps: &mut [Frame],
    feedback_latches: &[(usize, usize)],
    bus_reads: &[&[Frame]],
    sends: &mut [Vec<Frame>],
) -> Result<usize> {
    let const_mods = build_const_mods(mods);
    let end = max_end.min(out.len());
    let mut stack: Vec<Frame> = Vec::with_capacity(4);
    let mut quiet = 0usize;
    let mut last = active_end;
    for sample in 0..end {
        let score_seconds = (score_start + sample) as f64 / sr;
        let pattern_seconds = sample as f64 / sr;
        stack.clear();
        stack.push(input.get(sample).copied().unwrap_or([0.0, 0.0]));
        let top = step_sample(
            nodes,
            processors,
            mods,
            &const_mods,
            &mut stack,
            sample,
            score_seconds,
            score_seconds,
            pattern_seconds,
            score_start,
            sr,
            refs,
            taps,
            feedback_latches,
            sends,
            bus_reads,
        )?;
        out[sample][0] += top[0];
        out[sample][1] += top[1];
        let main_audible = top[0].abs() > 1e-5 || top[1].abs() > 1e-5;
        let send_audible = sends.iter().any(|buffer| {
            buffer
                .get(sample)
                .is_some_and(|frame| frame[0].abs() > 1e-5 || frame[1].abs() > 1e-5)
        });
        if main_audible {
            last = sample + 1;
        }
        if main_audible || send_audible {
            quiet = 0;
        } else {
            quiet += 1;
        }
        // Strict comparison ensures a delayed echo landing right on the
        // quiet-window boundary is still processed.
        if sample + 1 >= active_end && quiet > quiet_samples {
            break;
        }
    }
    Ok(last.max(active_end))
}
