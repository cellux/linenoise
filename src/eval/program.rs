//! Compiled stack-DSP program representation and per-sample execution engine.

use std::sync::Arc;

use crate::dsp::{
    pop_frame, BlockCtx, BlockModEval, DspProcessor, DspSpec, Frame, InstanceCtx, ModEval, ModId,
    ProcessCtx, BLOCK_SIZE,
};
use crate::error::{Error, Result};
use crate::eval::signal::{FastMod, ResolvedSignal, SignalTrack, VoiceRefs};
use crate::params::SeqKind;
use crate::progress::{RenderProgress, Shutdown, PROGRESS_CHUNK};
use crate::signal::LfoSync;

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

/// Compute the voice's constant pitch (`pitch + transpose + pitch_offset`) when
/// both `pitch` and `transpose` are constant finite scalars.
fn resolve_const_voice_pitch(refs: &VoiceRefs) -> Option<f64> {
    let pitch = match refs.pitch {
        Some(SignalTrack::Const(v)) if v.is_finite() => *v,
        _ => return None,
    };
    let transpose = match refs.transpose {
        Some(SignalTrack::Const(v)) if v.is_finite() => *v,
        None => 0.0,
        _ => return None,
    };
    let total = pitch + transpose + refs.pitch_offset;
    total.is_finite().then_some(total)
}

/// Compute the voice's constant amplitude when `refs.amp` is a finite constant.
fn resolve_const_voice_amp(refs: &VoiceRefs) -> Option<f64> {
    match refs.amp {
        Some(SignalTrack::Const(v)) if v.is_finite() => Some(*v),
        _ => None,
    }
}

/// Build the per-voice constant table and flat fast-mod table for `mods`.
///
/// Constant expressions (including `$pitch`, `$pitch + 12`, `$amp`, etc. when
/// the voice's pitch/amp are constant) fold directly into `const_mods` for a
/// zero-dispatch load; affine envelopes, LFOs, ramps, and taps compile to
/// [`FastMod`] entries evaluated without recursive tree walking.
fn build_mod_tables(mods: &[SignalTrack], refs: &VoiceRefs) -> (Vec<f64>, Vec<FastMod>, f64) {
    let const_pitch = resolve_const_voice_pitch(refs);
    let const_amp = resolve_const_voice_amp(refs);
    let mut const_mods = Vec::with_capacity(mods.len());
    let mut fast_mods = Vec::with_capacity(mods.len());
    for track in mods {
        let fast = track.compile_fast(const_pitch, const_amp);
        match fast {
            FastMod::Const(v) => const_mods.push(v),
            _ => const_mods.push(f64::NAN),
        }
        fast_mods.push(fast);
    }
    (const_mods, fast_mods, const_pitch.unwrap_or(f64::NAN))
}

/// Sample-time dynamic evaluator implementing [`ModEval`].
struct SampleEval<'a> {
    sample: usize,
    elapsed: f64,
    score_seconds: f64,
    pattern_seconds: f64,
    refs: &'a VoiceRefs<'a>,
    mods: &'a [SignalTrack],
    fast_mods: &'a [FastMod],
    taps: &'a [Frame],
}

impl ModEval for SampleEval<'_> {
    #[inline(always)]
    fn eval_mod(&self, id: ModId, line: usize) -> Result<f64> {
        let value = match self.fast_mods[id] {
            FastMod::Const(v) => v,
            FastMod::AffineEnv {
                offset,
                scale,
                recipe,
            } => offset + scale * recipe.value(self.elapsed, self.refs.gate),
            FastMod::AffineLfo {
                offset,
                scale,
                recipe,
            } => {
                let base = match recipe.sync {
                    LfoSync::Key => self.elapsed,
                    LfoSync::Free => self.score_seconds,
                    LfoSync::Pattern => self.pattern_seconds,
                };
                offset + scale * recipe.value(recipe.phase + base * recipe.freq)
            }
            FastMod::AffineRamp {
                offset,
                scale,
                recipe,
            } => {
                let t = match recipe.sync {
                    LfoSync::Key => self.elapsed,
                    LfoSync::Free => self.score_seconds,
                    LfoSync::Pattern => self.pattern_seconds,
                };
                offset + scale * recipe.value(t)
            }
            FastMod::AffineTap { offset, scale, id } => {
                let v = self
                    .taps
                    .get(id)
                    .map(|frame| 0.5 * (frame[0] + frame[1]))
                    .unwrap_or(0.0);
                offset + scale * v
            }
            FastMod::Dynamic => self.mods[id].eval(
                self.sample,
                self.elapsed,
                self.score_seconds,
                self.pattern_seconds,
                self.refs,
                line,
                self.taps,
            )?,
        };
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
#[inline(always)]
fn step_sample(
    nodes: &[DspNode],
    processors: &mut [Box<dyn DspProcessor>],
    mods: &[SignalTrack],
    const_mods: &[f64],
    fast_mods: &[FastMod],
    const_voice_pitch: f64,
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
                    fast_mods,
                    taps,
                };
                let ctx = ProcessCtx::new(sr, const_mods, const_voice_pitch, &eval);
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
                    fast_mods,
                    taps,
                };
                let ctx = ProcessCtx::new(sr, const_mods, const_voice_pitch, &eval);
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
                    fast_mods,
                    taps,
                };
                let ctx = ProcessCtx::new(sr, const_mods, const_voice_pitch, &eval);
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
                    fast_mods,
                    taps,
                };
                let ctx = ProcessCtx::new(sr, const_mods, const_voice_pitch, &eval);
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
                    fast_mods,
                    taps,
                };
                let ctx = ProcessCtx::new(sr, const_mods, const_voice_pitch, &eval);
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

/// Block-time dynamic evaluator implementing [`BlockModEval`] over a
/// contiguous chunk `[block_start, block_start + len)`.
struct BlockEval<'a> {
    voice_start: usize,
    block_start: usize,
    len: usize,
    score_start: usize,
    inv_sr: f64,
    refs: &'a VoiceRefs<'a>,
    mods: &'a [SignalTrack],
    fast_mods: &'a [FastMod],
    taps: &'a [[Frame; BLOCK_SIZE]],
}

impl BlockEval<'_> {
    fn base_sample(&self, sync: LfoSync) -> usize {
        match sync {
            LfoSync::Key => self.block_start - self.voice_start,
            LfoSync::Free => self.score_start + self.block_start,
            LfoSync::Pattern => self.block_start,
        }
    }

    /// Walk a compound signal once per block. Keep the scalar arithmetic order,
    /// including the two multiplications in an LFO's time base. Fall back to
    /// sample order for fallible operations so the first diagnostic is unchanged.
    fn try_eval_block(&self, track: &SignalTrack, out: &mut [f64]) -> Option<()> {
        use SignalTrack::*;
        match track {
            Const(value) => out.fill(*value),
            Env(recipe) => {
                let base = self.block_start - self.voice_start;
                for (i, dst) in out.iter_mut().enumerate() {
                    *dst = recipe.value((base + i) as f64 * self.inv_sr, self.refs.gate);
                }
            }
            Lfo(recipe) => {
                let base = self.base_sample(recipe.sync);
                recipe.eval_block(
                    out,
                    |i| (base + i) as f64 * self.inv_sr * recipe.freq,
                    0.0,
                    1.0,
                );
            }
            Ramp(recipe) => {
                let base = self.base_sample(recipe.sync);
                for (i, dst) in out.iter_mut().enumerate() {
                    *dst = recipe.value((base + i) as f64 * self.inv_sr);
                }
            }
            Tap(id) => {
                let tap = self.taps.get(*id)?;
                for (dst, frame) in out.iter_mut().zip(tap) {
                    *dst = 0.5 * (frame[0] + frame[1]);
                }
            }
            VoiceAmp => self.try_eval_block(self.refs.amp?, out)?,
            VoicePitch => {
                self.try_eval_block(self.refs.pitch?, out)?;
                let mut transpose = [0.0; BLOCK_SIZE];
                if let Some(track) = self.refs.transpose {
                    self.try_eval_block(track, &mut transpose[..out.len()])?;
                }
                for (v, t) in out.iter_mut().zip(transpose) {
                    *v = *v + t + self.refs.pitch_offset;
                }
            }
            Neg(inner) => {
                self.try_eval_block(inner, out)?;
                for v in out {
                    *v = -*v;
                }
            }
            Add(a, b) | Sub(a, b) | Mul(a, b) => {
                self.try_eval_block(a, out)?;
                let mut rhs = [0.0; BLOCK_SIZE];
                let rhs = &mut rhs[..out.len()];
                self.try_eval_block(b, rhs)?;
                let pairs = out.iter_mut().zip(rhs.iter());
                match track {
                    Add(..) => pairs.for_each(|(x, y)| *x += y),
                    Sub(..) => pairs.for_each(|(x, y)| *x -= y),
                    _ => pairs.for_each(|(x, y)| *x *= y),
                }
            }
            Scalar(points) => {
                for (i, dst) in out.iter_mut().enumerate() {
                    *dst = super::signal::scalar_at(points, self.block_start + i);
                }
            }
            Slide(segments) => {
                for (i, dst) in out.iter_mut().enumerate() {
                    *dst = super::signal::slide_at(segments, self.block_start + i);
                }
            }
            Db(_) | Degree { .. } | Div(..) => return None,
        }
        Some(())
    }

    #[inline(always)]
    fn eval_fast_at(&self, offset: usize, id: ModId, line: usize) -> Result<f64> {
        let sample = self.block_start + offset;
        let elapsed = (sample - self.voice_start) as f64 * self.inv_sr;
        let score_seconds = (self.score_start + sample) as f64 * self.inv_sr;
        let pattern_seconds = sample as f64 * self.inv_sr;
        let value = match self.fast_mods[id] {
            FastMod::Const(v) => v,
            FastMod::AffineEnv {
                offset: bias,
                scale,
                recipe,
            } => bias + scale * recipe.value(elapsed, self.refs.gate),
            FastMod::AffineLfo {
                offset: bias,
                scale,
                recipe,
            } => {
                let base = match recipe.sync {
                    LfoSync::Key => elapsed,
                    LfoSync::Free => score_seconds,
                    LfoSync::Pattern => pattern_seconds,
                };
                bias + scale * recipe.value(recipe.phase + base * recipe.freq)
            }
            FastMod::AffineRamp {
                offset: bias,
                scale,
                recipe,
            } => {
                let t = match recipe.sync {
                    LfoSync::Key => elapsed,
                    LfoSync::Free => score_seconds,
                    LfoSync::Pattern => pattern_seconds,
                };
                bias + scale * recipe.value(t)
            }
            FastMod::AffineTap {
                offset: bias,
                scale,
                id: tap_id,
            } => {
                let frame = self
                    .taps
                    .get(tap_id)
                    .map(|buf| buf[offset])
                    .unwrap_or([0.0, 0.0]);
                bias + scale * (0.5 * (frame[0] + frame[1]))
            }
            FastMod::Dynamic => {
                let mut sample_taps = [([0.0; 2]); 16];
                let tap_slice = if self.taps.len() <= sample_taps.len() {
                    for (dst, src) in sample_taps.iter_mut().zip(self.taps.iter()) {
                        *dst = src[offset];
                    }
                    &sample_taps[..self.taps.len()]
                } else {
                    // Fallback allocation only for blocks with >16 simultaneous taps.
                    let owned: Vec<Frame> = self.taps.iter().map(|buf| buf[offset]).collect();
                    let value = self.mods[id].eval(
                        sample,
                        elapsed,
                        score_seconds,
                        pattern_seconds,
                        self.refs,
                        line,
                        &owned,
                    )?;
                    if !value.is_finite() {
                        return Err(Error::at(
                            line,
                            "signal expression produced a non-finite value",
                        ));
                    }
                    return Ok(value);
                };
                self.mods[id].eval(
                    sample,
                    elapsed,
                    score_seconds,
                    pattern_seconds,
                    self.refs,
                    line,
                    tap_slice,
                )?
            }
        };
        if !value.is_finite() {
            return Err(Error::at(
                line,
                "signal expression produced a non-finite value",
            ));
        }
        Ok(value)
    }
}

impl BlockModEval for BlockEval<'_> {
    fn eval_mod_block(&self, id: ModId, line: usize, out: &mut [f64; BLOCK_SIZE]) -> Result<()> {
        let len = self.len;
        let inv_sr = self.inv_sr;
        match self.fast_mods[id] {
            FastMod::Const(v) => {
                out[..len].fill(v);
            }
            FastMod::AffineEnv {
                offset: bias,
                scale,
                recipe,
            } => {
                let gate = self.refs.gate;
                let base_elapsed = self.block_start - self.voice_start;
                recipe.eval_affine_block(&mut out[..len], base_elapsed, inv_sr, gate, bias, scale);
            }
            FastMod::AffineLfo {
                offset: bias,
                scale,
                recipe,
            } => {
                let base_idx = self.base_sample(recipe.sync);
                let step = inv_sr * recipe.freq;
                recipe.eval_affine_block(&mut out[..len], base_idx, step, bias, scale);
            }
            FastMod::AffineRamp {
                offset: bias,
                scale,
                recipe,
            } => {
                let base_idx = self.base_sample(recipe.sync);
                for (i, dst) in out[..len].iter_mut().enumerate() {
                    let t = (base_idx + i) as f64 * inv_sr;
                    *dst = bias + scale * recipe.value(t);
                }
            }
            FastMod::AffineTap {
                offset: bias,
                scale,
                id: tap_id,
            } => {
                if let Some(buf) = self.taps.get(tap_id) {
                    for i in 0..len {
                        let v = bias + scale * (0.5 * (buf[i][0] + buf[i][1]));
                        if !v.is_finite() {
                            return Err(Error::at(
                                line,
                                "signal expression produced a non-finite value",
                            ));
                        }
                        out[i] = v;
                    }
                } else {
                    out[..len].fill(bias);
                }
            }
            FastMod::Dynamic => {
                let out = &mut out[..len];
                if self.try_eval_block(&self.mods[id], out).is_none() {
                    for (i, dst) in out.iter_mut().enumerate() {
                        *dst = self.eval_fast_at(i, id, line)?;
                    }
                } else if out.iter().any(|v| !v.is_finite()) {
                    return Err(Error::at(
                        line,
                        "signal expression produced a non-finite value",
                    ));
                }
            }
        }
        Ok(())
    }

    fn voice_pitch_block(&self, line: usize, out: &mut [f64; BLOCK_SIZE]) -> Result<()> {
        let out = &mut out[..self.len];
        if self.try_eval_block(&SignalTrack::VoicePitch, out).is_none() {
            for (i, dst) in out.iter_mut().enumerate() {
                *dst = self.voice_pitch_at(i, line)?;
            }
        }
        Ok(())
    }

    #[inline(always)]
    fn eval_mod_at(&self, offset: usize, id: ModId, line: usize) -> Result<f64> {
        self.eval_fast_at(offset, id, line)
    }

    #[inline]
    fn voice_pitch_at(&self, offset: usize, line: usize) -> Result<f64> {
        let sample = self.block_start + offset;
        let elapsed = (sample - self.voice_start) as f64 * self.inv_sr;
        let score_seconds = (self.score_start + sample) as f64 * self.inv_sr;
        let pattern_seconds = sample as f64 * self.inv_sr;
        let pitch = match self.refs.pitch {
            Some(SignalTrack::Const(value)) => *value,
            Some(track) => track.eval(
                sample,
                elapsed,
                score_seconds,
                pattern_seconds,
                self.refs,
                line,
                &[],
            )?,
            None => return Err(Error::at(line, "filter key tracking needs a voice pitch")),
        };
        let transpose = match self.refs.transpose {
            Some(SignalTrack::Const(value)) => *value,
            Some(track) => track.eval(
                sample,
                elapsed,
                score_seconds,
                pattern_seconds,
                self.refs,
                line,
                &[],
            )?,
            None => 0.0,
        };
        Ok(pitch + transpose + self.refs.pitch_offset)
    }
}

/// Add a voice to its output slice. Frame zero corresponds to pattern sample
/// `start`, even when the slice is a private unison buffer.
#[allow(clippy::too_many_arguments, clippy::needless_range_loop)]
pub(crate) fn execute_program(
    nodes: &[DspNode],
    processors: &mut [Box<dyn DspProcessor>],
    mods: &[SignalTrack],
    refs: &VoiceRefs,
    buffer: &mut [Frame],
    start: usize,
    score_start: usize,
    sr: f64,
    out_gain: Frame,
    taps: &mut [Frame],
    feedback_latches: &[(usize, usize)],
    bus_reads: &[&[Frame]],
    progress: &dyn RenderProgress,
    shutdown: &dyn Shutdown,
) -> Result<()> {
    if buffer.is_empty() {
        return Ok(());
    }
    let (const_mods, fast_mods, const_voice_pitch) = build_mod_tables(mods, refs);
    let inv_sr = 1.0 / sr;

    // Feedback-free pre-bus programs run in 64-sample blocks, slashing
    // per-sample interpreter and virtual-dispatch overhead while producing
    // bit-identical output.
    if feedback_latches.is_empty() {
        return execute_program_blocks(
            nodes,
            processors,
            mods,
            &const_mods,
            &fast_mods,
            const_voice_pitch,
            refs,
            buffer,
            start,
            score_start,
            sr,
            inv_sr,
            out_gain,
            taps.len(),
            bus_reads,
            progress,
            shutdown,
        );
    }

    let mut stack: Vec<Frame> = Vec::with_capacity(4);
    let mut sends: Vec<Vec<Frame>> = Vec::new();
    let mut accum = 0usize;
    for (offset, frame) in buffer.iter_mut().enumerate() {
        let sample = start + offset;
        if accum >= PROGRESS_CHUNK {
            if shutdown.is_shutdown() {
                return Ok(());
            }
            progress.inc(accum as u64);
            accum = 0;
        }
        let elapsed = (sample - start) as f64 * inv_sr;
        let score_seconds = (score_start + sample) as f64 * inv_sr;
        let pattern_seconds = sample as f64 * inv_sr;
        stack.clear();
        let top = step_sample(
            nodes,
            processors,
            mods,
            &const_mods,
            &fast_mods,
            const_voice_pitch,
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
        frame[0] += top[0] * out_gain[0];
        frame[1] += top[1] * out_gain[1];
        accum += 1;
    }
    if accum > 0 {
        progress.inc(accum as u64);
    }
    Ok(())
}

/// Block-buffered executor for feedback-free pre-bus voice programs.
#[allow(clippy::too_many_arguments, clippy::needless_range_loop)]
fn execute_program_blocks(
    nodes: &[DspNode],
    processors: &mut [Box<dyn DspProcessor>],
    mods: &[SignalTrack],
    const_mods: &[f64],
    fast_mods: &[FastMod],
    const_voice_pitch: f64,
    refs: &VoiceRefs,
    buffer: &mut [Frame],
    start: usize,
    score_start: usize,
    sr: f64,
    inv_sr: f64,
    out_gain: Frame,
    tap_count: usize,
    bus_reads: &[&[Frame]],
    progress: &dyn RenderProgress,
    shutdown: &dyn Shutdown,
) -> Result<()> {
    let mut stack: Vec<[Frame; BLOCK_SIZE]> = Vec::with_capacity(4);
    let mut block_taps: Vec<[Frame; BLOCK_SIZE]> = vec![[[0.0; 2]; BLOCK_SIZE]; tap_count];
    let mut mod_buf = [0.0f64; BLOCK_SIZE];
    let mut accum = 0usize;

    for (block, dst) in buffer.chunks_mut(BLOCK_SIZE).enumerate() {
        let block_start = start + block * BLOCK_SIZE;
        if shutdown.is_shutdown() {
            return Ok(());
        }
        let len = dst.len();
        stack.clear();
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
                    if stack.pop().is_none() {
                        return Err(Error::at(line, "stack underflow"));
                    }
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
                DspOp::Add => {
                    let b = stack
                        .pop()
                        .ok_or_else(|| Error::at(line, "stack underflow"))?;
                    let a = stack
                        .last_mut()
                        .ok_or_else(|| Error::at(line, "stack underflow"))?;
                    for i in 0..len {
                        a[i][0] += b[i][0];
                        a[i][1] += b[i][1];
                    }
                }
                DspOp::Sub => {
                    let b = stack
                        .pop()
                        .ok_or_else(|| Error::at(line, "stack underflow"))?;
                    let a = stack
                        .last_mut()
                        .ok_or_else(|| Error::at(line, "stack underflow"))?;
                    for i in 0..len {
                        a[i][0] -= b[i][0];
                        a[i][1] -= b[i][1];
                    }
                }
                DspOp::Mul => {
                    let b = stack
                        .pop()
                        .ok_or_else(|| Error::at(line, "stack underflow"))?;
                    let a = stack
                        .last_mut()
                        .ok_or_else(|| Error::at(line, "stack underflow"))?;
                    for i in 0..len {
                        a[i][0] *= b[i][0];
                        a[i][1] *= b[i][1];
                    }
                }
                DspOp::Mix { balance } => {
                    let b = stack
                        .pop()
                        .ok_or_else(|| Error::at(line, "stack underflow"))?;
                    let a = stack
                        .last_mut()
                        .ok_or_else(|| Error::at(line, "stack underflow"))?;
                    let val = const_mods[*balance];
                    if !val.is_nan() {
                        let bal = val.clamp(0.0, 1.0);
                        let inv = 1.0 - bal;
                        for i in 0..len {
                            a[i][0] = inv * a[i][0] + bal * b[i][0];
                            a[i][1] = inv * a[i][1] + bal * b[i][1];
                        }
                    } else {
                        let eval = BlockEval {
                            voice_start: start,
                            block_start,
                            len,
                            score_start,
                            inv_sr,
                            refs,
                            mods,
                            fast_mods,
                            taps: &block_taps,
                        };
                        eval.eval_mod_block(*balance, line, &mut mod_buf)?;
                        for i in 0..len {
                            let bal = mod_buf[i].clamp(0.0, 1.0);
                            let inv = 1.0 - bal;
                            a[i][0] = inv * a[i][0] + bal * b[i][0];
                            a[i][1] = inv * a[i][1] + bal * b[i][1];
                        }
                    }
                }
                DspOp::Gain { level } => {
                    let a = stack
                        .last_mut()
                        .ok_or_else(|| Error::at(line, "stack underflow"))?;
                    let val = const_mods[*level];
                    if !val.is_nan() {
                        for i in 0..len {
                            a[i][0] *= val;
                            a[i][1] *= val;
                        }
                    } else {
                        let eval = BlockEval {
                            voice_start: start,
                            block_start,
                            len,
                            score_start,
                            inv_sr,
                            refs,
                            mods,
                            fast_mods,
                            taps: &block_taps,
                        };
                        eval.eval_mod_block(*level, line, &mut mod_buf)?;
                        for i in 0..len {
                            let g = mod_buf[i];
                            a[i][0] *= g;
                            a[i][1] *= g;
                        }
                    }
                }
                DspOp::Send { .. } => {
                    // Pre-bus sections never contain `send`.
                }
                DspOp::ReadTap(id) => {
                    let mut out = [[0.0; 2]; BLOCK_SIZE];
                    if let Some(src) = block_taps.get(*id) {
                        out[..len].copy_from_slice(&src[..len]);
                    }
                    stack.push(out);
                }
                DspOp::WriteTap { id, pop } => {
                    let top = stack
                        .last()
                        .ok_or_else(|| Error::at(line, "stack underflow"))?;
                    if let Some(dst) = block_taps.get_mut(*id) {
                        dst[..len].copy_from_slice(&top[..len]);
                    }
                    if *pop {
                        stack.pop();
                    }
                }
                DspOp::PushSignal(id) => {
                    let mut out = [[0.0; 2]; BLOCK_SIZE];
                    let val = const_mods[*id];
                    if !val.is_nan() {
                        out[..len].fill([val, val]);
                    } else {
                        let eval = BlockEval {
                            voice_start: start,
                            block_start,
                            len,
                            score_start,
                            inv_sr,
                            refs,
                            mods,
                            fast_mods,
                            taps: &block_taps,
                        };
                        eval.eval_mod_block(*id, line, &mut mod_buf)?;
                        for i in 0..len {
                            out[i] = [mod_buf[i], mod_buf[i]];
                        }
                    }
                    stack.push(out);
                }
                DspOp::ReadBus(index) => {
                    let mut out = [[0.0; 2]; BLOCK_SIZE];
                    if let Some(bus) = bus_reads.get(*index) {
                        let base = score_start + block_start;
                        for i in 0..len {
                            out[i] = bus.get(base + i).copied().unwrap_or([0.0, 0.0]);
                        }
                    }
                    stack.push(out);
                }
                DspOp::Block(spec) => {
                    let (need, delta) = spec.stack_effect();
                    let need_u = need as usize;
                    let produces_u = (need + delta) as usize;
                    let eval = BlockEval {
                        voice_start: start,
                        block_start,
                        len,
                        score_start,
                        inv_sr,
                        refs,
                        mods,
                        fast_mods,
                        taps: &block_taps,
                    };
                    let ctx = BlockCtx::new(sr, len, const_mods, const_voice_pitch, &eval);
                    processors[proc_idx]
                        .process_block(&mut stack, &ctx, need_u, produces_u, line)?;
                    proc_idx += 1;
                }
            }
        }
        let top = stack.last().ok_or_else(|| {
            Error::at(
                nodes.first().map(|n| n.line).unwrap_or(0),
                "block produced no signal",
            )
        })?;
        let (gl, gr) = (out_gain[0], out_gain[1]);
        for i in 0..len {
            dst[i][0] += top[i][0] * gl;
            dst[i][1] += top[i][1] * gr;
        }
        accum += len;
        if accum >= PROGRESS_CHUNK {
            progress.inc(accum as u64);
            accum = 0;
        }
    }
    if accum > 0 {
        progress.inc(accum as u64);
    }
    Ok(())
}

pub(super) enum BusInput<'a> {
    /// Mix into an existing destination, or read an immutable score bus.
    Separate(&'a [Frame]),
    /// A command owns its buffer. Consume each frame before replacing it,
    /// avoiding a second full-length allocation for the processed output.
    InPlace,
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
    input: BusInput<'_>,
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
    progress: &dyn RenderProgress,
    shutdown: &dyn Shutdown,
    progress_budget: u64,
) -> Result<usize> {
    let (const_mods, fast_mods, const_voice_pitch) = build_mod_tables(mods, refs);
    let inv_sr = 1.0 / sr;
    let end = max_end.min(out.len());
    let mut stack: Vec<Frame> = Vec::with_capacity(4);
    let mut quiet = 0usize;
    let mut last = active_end;
    let mut accum = 0usize;
    let mut reported = 0u64;
    for sample in 0..end {
        if accum >= PROGRESS_CHUNK {
            if shutdown.is_shutdown() {
                return Ok(last.max(active_end));
            }
            if let Some(target) = post_bus_progress(sample, active_end, progress_budget) {
                if target > reported {
                    progress.inc(target - reported);
                    reported = target;
                }
            }
            accum = 0;
        }
        let score_seconds = (score_start + sample) as f64 * inv_sr;
        let pattern_seconds = sample as f64 * inv_sr;
        stack.clear();
        stack.push(match input {
            BusInput::Separate(frames) => frames.get(sample).copied().unwrap_or_default(),
            BusInput::InPlace => std::mem::take(&mut out[sample]),
        });
        let top = step_sample(
            nodes,
            processors,
            mods,
            &const_mods,
            &fast_mods,
            const_voice_pitch,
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
        accum += 1;
    }
    if shutdown.is_shutdown() {
        return Ok(last.max(active_end));
    }
    if progress_budget > reported {
        progress.inc(progress_budget - reported);
    }
    Ok(last.max(active_end))
}

/// Scale the sample position within `active_end` to `progress_budget` units.
fn post_bus_progress(sample: usize, active_end: usize, progress_budget: u64) -> Option<u64> {
    if active_end == 0 {
        return None;
    }
    let target =
        ((sample.min(active_end) as u128 * progress_budget as u128) / active_end as u128) as u64;
    Some(target)
}
