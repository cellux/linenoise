//! Command materialization, tie grouping, and per-voice track construction.

use std::collections::HashMap;
use std::sync::Arc;

use crate::error::{Error, Result};
use crate::eval::program::{BlockTemplate, DspOp, VoiceProgram};
use crate::eval::signal::{
    collect_env_duration_with_taps, slide_track, ResolvedSignal, SignalParam, SignalTrack,
};
use crate::eval::to_sample_index;
use crate::expr::{self, Expr};
use crate::params::{self, SeqKind, SlotSeq, SlotValue, TimedExpr, TimedValue};
use crate::scale::degree_f64_to_midi;

/// Convert a resolved slot value into a typed timed value at `bpm`.
fn slot_timed(value: &SlotValue, bpm: f64) -> Option<TimedValue> {
    match value {
        SlotValue::Scalar(number) => Some(TimedValue::Num(*number)),
        SlotValue::Dur(amount, unit) => {
            Some(TimedValue::Dur(params::to_seconds(*amount, *unit, bpm)))
        }
        SlotValue::Chord(_) => None,
    }
}

/// Count of literal chord nodes anywhere in `signal` (including slide targets).
fn literal_chord_count(signal: &ResolvedSignal) -> usize {
    match signal {
        ResolvedSignal::Chord(_) => 1,
        ResolvedSignal::Neg(e) => literal_chord_count(e),
        ResolvedSignal::Db(e) => literal_chord_count(e),
        ResolvedSignal::Slide { target, .. } => expr::chord_count(target),
        ResolvedSignal::Add(a, b)
        | ResolvedSignal::Sub(a, b)
        | ResolvedSignal::Mul(a, b)
        | ResolvedSignal::Div(a, b) => literal_chord_count(a) + literal_chord_count(b),
        _ => 0,
    }
}

/// The length of a literal chord anywhere in `signal`, if present.
fn literal_chord_len(signal: &ResolvedSignal) -> Option<usize> {
    match signal {
        ResolvedSignal::Chord(values) => Some(values.len()),
        ResolvedSignal::Neg(e) => literal_chord_len(e),
        ResolvedSignal::Db(e) => literal_chord_len(e),
        ResolvedSignal::Slide { target, .. } => expr::chord_len(target),
        ResolvedSignal::Add(a, b)
        | ResolvedSignal::Sub(a, b)
        | ResolvedSignal::Mul(a, b)
        | ResolvedSignal::Div(a, b) => literal_chord_len(a).or_else(|| literal_chord_len(b)),
        _ => None,
    }
}

/// Relative tolerance used when comparing cumulative step durations against a
/// pattern's logical length, preventing floating-point sum drift (e.g.
/// `16 * (60/72)` vs `16 * 60 / 72`) from triggering a phantom extra fill step.
pub(crate) const FILL_REL_EPS: f64 = 1e-12;

/// One command's parsed, slot-resolved recipe.
#[derive(Debug)]
pub(crate) struct CommandRecipe {
    pub line: usize,
    pub pitch: SignalParam,
    pub degree: Option<SignalParam>,
    pub transpose: SignalParam,
    pub amp: SignalParam,
    pub step: TimedExpr,
    pub duration: TimedExpr,
    pub tie: Expr,
    pub pitch_map: HashMap<String, SlotSeq>,
    pub degree_map: HashMap<String, SlotSeq>,
    pub transpose_map: HashMap<String, SlotSeq>,
    pub amp_map: HashMap<String, SlotSeq>,
    pub step_map: HashMap<String, SlotSeq>,
    pub duration_map: HashMap<String, SlotSeq>,
    pub tie_map: HashMap<String, SlotSeq>,
    pub root: f64,
    pub scale_offsets: Arc<[u32]>,
    pub bpm: f64,
    pub sample_rate: f64,
    /// The compiled instrument block, named or inline.
    pub dsp: Arc<BlockTemplate>,
    /// Numeric sequence slots referenced by the block's DSP expressions.
    pub dsp_slots: HashMap<String, SlotSeq>,
    /// Amp sequence slots referenced by `osc amp=` / `gain level=`.
    pub dsp_amp_slots: HashMap<String, SlotSeq>,
    /// Duration sequence slots referenced by DSP duration mods, pre-converted
    /// to plain seconds at the command's `bpm`.
    pub dsp_duration_slots: HashMap<String, SlotSeq>,
    /// `>>@NAME` exclusive primary destination (defaults to `@master`).
    pub route: Option<String>,
    /// `>@NAME*EXPR` parallel sends with resolved scalar gains.
    pub sends: Vec<(String, f64)>,
}

/// One materialized note event.
#[derive(Debug)]
pub(crate) struct NoteValues {
    pub onset_sample: usize,
    pub onset_seconds: f64,
    pub dur_seconds: f64,
    /// A `tie=1` on this step.
    pub explicit_tie: bool,
    /// A `-` sustain in a `pitch=` or `degree=` slot on this step.
    pub auto_tie: bool,
}

/// Per-note values materialized for one command.
#[derive(Debug)]
pub(crate) struct CommandValues {
    pub notes: Vec<NoteValues>,
    /// The command's exact logical duration in seconds (the sum of its steps).
    pub logical_duration: f64,
    /// The sample index of the command's logical end.
    pub logical_end_sample: usize,
}

#[derive(Debug)]
pub(crate) struct PreparedCommand {
    pub recipe: CommandRecipe,
    pub values: CommandValues,
}

/// A runtime voice: an oscillator or block program with its own pitch,
/// transpose, amplitude, and gate timing.
#[derive(Debug)]
pub(crate) struct Voice {
    pub start: usize,
    pub end: usize,
    /// The gate time relative to the voice start, in seconds.
    pub gate: f64,
    pub pitch: SignalTrack,
    pub transpose: SignalTrack,
    pub amp: SignalTrack,
    /// Index into the owning pattern's command metadata.
    pub command: usize,
    /// The instrument block program.
    pub program: VoiceProgram,
}

/// The command-level post-bus section shared by a command's voices.
#[derive(Debug)]
pub(crate) struct CommandMeta {
    pub line: usize,
    pub bus: bool,
    pub template: Arc<BlockTemplate>,
    pub post_mods: Vec<SignalTrack>,
    /// `>>@NAME` primary destination (defaults to `@master`).
    pub route: String,
    /// `>@NAME*EXPR` parallel sends with resolved gains.
    pub sends: Vec<(String, f64)>,
    /// Sample index where the command's voices and logical time end.
    pub active_end: usize,
    /// Required consecutive quiet samples before a tail may stop.
    pub quiet_samples: usize,
    /// Last sample index a tail may reach (`active_end + tail`).
    pub max_end: usize,
}

/// One committed pattern: all voices that start at the same pattern time.
pub(crate) struct Pattern {
    pub voices: Vec<Voice>,
    pub commands: Vec<CommandMeta>,
    /// The pattern's exact logical duration (the maximum command duration).
    pub logical_duration: f64,
    /// The rendered buffer length (the longest command logical end or tail).
    pub rendered_len: usize,
}

impl CommandRecipe {
    /// The command's natural note count: the longest sequence it references.
    pub(crate) fn note_count(&self) -> usize {
        let mut count = 1;
        for map in [
            &self.pitch_map,
            &self.degree_map,
            &self.transpose_map,
            &self.amp_map,
            &self.step_map,
            &self.duration_map,
            &self.tie_map,
            &self.dsp_slots,
            &self.dsp_amp_slots,
            &self.dsp_duration_slots,
        ] {
            for sequence in map.values() {
                count = count.max(sequence.len());
            }
        }
        count
    }

    fn step_at(&self, index: usize) -> Result<f64> {
        let resolve = |name: &str| {
            self.step_map
                .get(name)
                .and_then(|s| s.value_at(index))
                .and_then(|v| slot_timed(v, self.bpm))
        };
        match params::eval_timed(&self.step, self.line, self.bpm, &resolve)? {
            Some(TimedValue::Dur(seconds)) if seconds.is_finite() && seconds > 0.0 => Ok(seconds),
            Some(TimedValue::Dur(_)) => Err(Error::at(
                self.line,
                "step must be a finite positive duration",
            )),
            Some(TimedValue::Num(_)) => Err(Error::at(
                self.line,
                "step must be a duration with a 'b', 's', or 'ms' unit",
            )),
            None => Err(Error::at(self.line, "step must not be a rest")),
        }
    }

    fn duration_at(&self, index: usize) -> Result<f64> {
        let resolve = |name: &str| {
            self.duration_map
                .get(name)
                .and_then(|s| s.value_at(index))
                .and_then(|v| slot_timed(v, self.bpm))
        };
        match params::eval_timed(&self.duration, self.line, self.bpm, &resolve)? {
            Some(TimedValue::Dur(seconds)) if seconds.is_finite() && seconds > 0.0 => Ok(seconds),
            Some(TimedValue::Dur(_)) => Err(Error::at(
                self.line,
                "dur must be a finite positive duration",
            )),
            Some(TimedValue::Num(_)) => Err(Error::at(
                self.line,
                "dur must be a duration with a 'b', 's', or 'ms' unit",
            )),
            None => Err(Error::at(self.line, "dur must not be a rest")),
        }
    }

    fn tie_at(&self, index: usize) -> Result<bool> {
        let resolve = |name: &str| self.tie_map.get(name).and_then(|s| s.at(index));
        match expr::eval(&self.tie, self.line, &resolve)? {
            None => Err(Error::at(self.line, "tie must not be a rest")),
            Some(value) => Ok(value != 0.0),
        }
    }

    fn note_is_rest(&self, index: usize) -> Result<bool> {
        if self.pitch.has_rest_at(index, &self.pitch_map) {
            return Ok(true);
        }
        if self.transpose.has_rest_at(index, &self.transpose_map) {
            return Ok(true);
        }
        if let Some(degree) = &self.degree {
            if degree.has_rest_at(index, &self.degree_map) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Reject expressions that combine more than one polyphonic source.
    fn check_chord_sources(&self) -> Result<()> {
        fn check(signal: &SignalParam, map: &HashMap<String, SlotSeq>, line: usize) -> Result<()> {
            let SignalParam::Expr(signal) = signal else {
                return Ok(());
            };
            let mut sources = literal_chord_count(signal);
            for name in signal.slots() {
                if map.get(&name).is_some_and(SlotSeq::has_chord) {
                    sources += 1;
                }
            }
            if sources > 1 {
                return Err(Error::at(
                    line,
                    "cannot combine multiple chord sources in one expression",
                ));
            }
            Ok(())
        }
        check(&self.pitch, &self.pitch_map, self.line)?;
        if let Some(degree) = &self.degree {
            check(degree, &self.degree_map, self.line)?;
        }
        Ok(())
    }

    /// True when the active pitch/degree expression draws on a chord source.
    fn pitch_is_polyphonic(&self) -> bool {
        fn has_chord(signal: &SignalParam, map: &HashMap<String, SlotSeq>) -> bool {
            match signal {
                SignalParam::Rest => false,
                SignalParam::Expr(signal) => {
                    literal_chord_len(signal).is_some()
                        || signal
                            .slots()
                            .iter()
                            .any(|name| map.get(name).is_some_and(SlotSeq::has_chord))
                }
            }
        }
        if let Some(degree) = &self.degree {
            return has_chord(degree, &self.degree_map);
        }
        has_chord(&self.pitch, &self.pitch_map)
    }

    /// The number of voices the pitch/degree expression produces at `index`.
    fn arity_at(&self, index: usize) -> usize {
        fn arity(signal: &SignalParam, map: &HashMap<String, SlotSeq>, index: usize) -> usize {
            let SignalParam::Expr(signal) = signal else {
                return 1;
            };
            if let Some(len) = literal_chord_len(signal) {
                return len;
            }
            for name in signal.slots() {
                if let Some(SlotValue::Chord(values)) =
                    map.get(&name).and_then(|seq| seq.value_at(index))
                {
                    return values.len();
                }
            }
            1
        }
        if let Some(degree) = &self.degree {
            return arity(degree, &self.degree_map, index);
        }
        arity(&self.pitch, &self.pitch_map, index)
    }

    /// True when a `pitch=` or `degree=` slot holds a `-` at `index`.
    fn auto_tie_at(&self, index: usize) -> bool {
        fn sustained(signal: &SignalParam, map: &HashMap<String, SlotSeq>, index: usize) -> bool {
            match signal {
                SignalParam::Rest => false,
                SignalParam::Expr(sig) => sig
                    .slots()
                    .iter()
                    .any(|name| map.get(name).is_some_and(|seq| seq.is_sustain(index))),
            }
        }
        sustained(&self.pitch, &self.pitch_map, index)
            || self
                .degree
                .as_ref()
                .is_some_and(|degree| sustained(degree, &self.degree_map, index))
    }

    /// Evaluate the recipe for `note_count` notes.
    pub(crate) fn materialize(&self, note_count: usize) -> Result<CommandValues> {
        let line = self.line;
        let dsp = &self.dsp;
        self.check_chord_sources()?;
        let mut notes = Vec::with_capacity(note_count);
        let mut onset_seconds = 0.0f64;
        for index in 0..note_count {
            let step = self.step_at(index)?;
            let dur = self.duration_at(index)?;
            let onset_sample = to_sample_index(onset_seconds * self.sample_rate, line)?;
            if let SignalParam::Expr(signal) = &self.pitch {
                signal.validate_scalars_at(index, &self.pitch_map, line)?;
            }
            if let SignalParam::Expr(signal) = &self.transpose {
                signal.validate_scalars_at(index, &self.transpose_map, line)?;
            }
            if let SignalParam::Expr(signal) = &self.amp {
                signal.validate_scalars_at(index, &self.amp_map, line)?;
            }
            for (signal, kind) in dsp.pre_bus.mods.iter().zip(dsp.pre_bus.mod_kinds.iter()) {
                signal.validate_scalars_at(index, self.dsp_slot_map(*kind), line)?;
            }
            if let Some(SignalParam::Expr(signal)) = &self.degree {
                signal.validate_scalars_at(index, &self.degree_map, line)?;
            }
            notes.push(NoteValues {
                onset_sample,
                onset_seconds,
                dur_seconds: dur,
                explicit_tie: self.tie_at(index)?,
                auto_tie: self.auto_tie_at(index),
            });
            onset_seconds += step;
        }
        for (signal, kind) in dsp.post_bus.mods.iter().zip(dsp.post_bus.mod_kinds.iter()) {
            signal.validate_scalars_at(0, self.dsp_slot_map(*kind), line)?;
        }
        let logical_end_sample = to_sample_index(onset_seconds * self.sample_rate, line)?;
        Ok(CommandValues {
            notes,
            logical_duration: onset_seconds,
            logical_end_sample,
        })
    }

    /// Materialize enough notes to reach `target_seconds` of logical time.
    pub(crate) fn fill(&self, target_seconds: f64) -> Result<CommandValues> {
        let cutoff = target_seconds * (1.0 - FILL_REL_EPS);
        let mut cumulative = 0.0f64;
        let mut count = 0usize;
        while cumulative < cutoff {
            cumulative += self.step_at(count)?;
            count += 1;
            if count > 100_000_000 {
                return Err(Error::at(self.line, "command is too long to fill"));
            }
        }
        self.materialize(count.max(self.note_count()))
    }

    /// Resolve materialized notes into independent voices.
    pub(crate) fn build_voices(&self, notes: &[NoteValues], command: usize) -> Result<Vec<Voice>> {
        let mut voices = Vec::new();
        let mut group: Vec<usize> = Vec::new();
        let mut voice_index = 0u64;
        for (index, note) in notes.iter().enumerate() {
            let rest = self.note_is_rest(index)?;
            // A rest wins over an auto-tie (so a rest in another slot cleanly
            // cuts the note), while an explicit tie still produces a tied rest.
            let tie = if rest {
                note.explicit_tie
            } else {
                note.explicit_tie || (note.auto_tie && !group.is_empty())
            };
            if tie {
                if group.is_empty() {
                    return Err(Error::at(
                        self.line,
                        "a tied note must follow a note in the same voice",
                    ));
                }
                group.push(index);
            } else {
                if !group.is_empty() {
                    self.push_voice_lanes(&group, notes, command, &mut voice_index, &mut voices)?;
                    group.clear();
                }
                if !rest {
                    group.push(index);
                }
            }
        }
        if !group.is_empty() {
            self.push_voice_lanes(&group, notes, command, &mut voice_index, &mut voices)?;
        }
        Ok(voices)
    }

    /// Expand one tied group across its chord lanes, appending one voice per
    /// lane. Non-rest steps in the group must share the same note count.
    fn push_voice_lanes(
        &self,
        group: &[usize],
        notes: &[NoteValues],
        command: usize,
        voice_index: &mut u64,
        voices: &mut Vec<Voice>,
    ) -> Result<()> {
        let arity = self.arity_at(group[0]);
        for &index in group {
            if self.note_is_rest(index)? {
                continue;
            }
            if self.arity_at(index) != arity {
                return Err(Error::at(
                    self.line,
                    "cannot tie chords with different note counts",
                ));
            }
        }
        for lane in 0..arity {
            voices.push(self.build_voice(group, notes, command, *voice_index, lane)?);
            *voice_index += 1;
        }
        Ok(())
    }

    fn build_voice(
        &self,
        group: &[usize],
        notes: &[NoteValues],
        command: usize,
        voice_index: u64,
        lane: usize,
    ) -> Result<Voice> {
        let first = &notes[group[0]];
        let last = &notes[*group.last().unwrap()];
        let gate_seconds = last.onset_seconds + last.dur_seconds;
        let gate = gate_seconds - first.onset_seconds;
        let pitch = self.build_pitch_track(group, notes, gate_seconds, lane)?;
        let transpose = self.build_transpose_track(group, notes, gate_seconds, lane)?;
        let amp = self.build_amp_track(group, notes, gate_seconds, lane)?;
        // Voice lifetime follows envelopes referenced by a pre-bus node's
        // lifetime mod: `gain level=` and any `DspSpec::lifetime_mod` (such as
        // `osc amp=`), including ones arriving via `$amp` or a signal tap.
        let env_dur = {
            let amp_dur = self.amp.max_env_duration(gate);
            let dsp = &self.dsp;
            let mut max_dur: Option<f64> = None;
            for node in &dsp.pre_bus.nodes {
                let lifetime = match &node.op {
                    DspOp::Gain { level } => Some(*level),
                    DspOp::Block(spec) => spec.lifetime_mod(),
                    _ => None,
                };
                if let Some(index) = lifetime {
                    collect_env_duration_with_taps(
                        &dsp.pre_bus.mods[index],
                        gate,
                        amp_dur,
                        &dsp.pre_bus.tap_env_sources,
                        &dsp.pre_bus.mods,
                        &mut max_dur,
                    );
                }
            }
            max_dur
        };
        let end_seconds = match env_dur {
            Some(dur) => gate_seconds.max(first.onset_seconds + dur),
            None => gate_seconds,
        };
        let end = to_sample_index(end_seconds * self.sample_rate, self.line)?;
        let program =
            self.build_program(&self.dsp, group, notes, gate_seconds, voice_index, lane)?;
        Ok(Voice {
            command,
            program,
            start: first.onset_sample,
            end: end.max(first.onset_sample),
            gate,
            pitch,
            transpose,
            amp,
        })
    }

    /// The slot map for a DSP mod, selected by its sequence kind.
    fn dsp_slot_map(&self, kind: SeqKind) -> &HashMap<String, SlotSeq> {
        match kind {
            SeqKind::Amp => &self.dsp_amp_slots,
            SeqKind::Duration => &self.dsp_duration_slots,
            _ => &self.dsp_slots,
        }
    }

    fn build_program(
        &self,
        template: &Arc<BlockTemplate>,
        group: &[usize],
        notes: &[NoteValues],
        gate_seconds: f64,
        voice_index: u64,
        lane: usize,
    ) -> Result<VoiceProgram> {
        let no_rest = |_index: usize| false;
        let mut mods = Vec::with_capacity(template.pre_bus.mods.len());
        for (signal, kind) in template
            .pre_bus
            .mods
            .iter()
            .zip(template.pre_bus.mod_kinds.iter())
        {
            mods.push(self.build_track(
                signal,
                group,
                notes,
                gate_seconds,
                self.dsp_slot_map(*kind),
                &no_rest,
                lane,
            )?);
        }
        Ok(VoiceProgram {
            template: template.clone(),
            mods,
            voice_index,
        })
    }

    fn build_pitch_track(
        &self,
        group: &[usize],
        notes: &[NoteValues],
        gate_seconds: f64,
        lane: usize,
    ) -> Result<SignalTrack> {
        let polyphonic = self.pitch_is_polyphonic();
        if let Some(degree) = &self.degree {
            let is_rest = |index: usize| degree.has_rest_at(index, &self.degree_map);
            let signal = match degree {
                SignalParam::Rest => return Ok(SignalTrack::Const(0.0)),
                SignalParam::Expr(signal) => signal,
            };
            if signal.is_pure() && !polyphonic {
                let mut points = Vec::new();
                for &index in group {
                    if is_rest(index) {
                        continue;
                    }
                    if let Some(value) = signal.eval_scalar(index, &self.degree_map, self.line)? {
                        let midi = degree_f64_to_midi(&self.scale_offsets, self.root, value)
                            .ok_or_else(|| {
                                Error::at(
                                    self.line,
                                    "degree must be a finite number within the exactly representable range",
                                )
                            })?;
                        if points.last().is_none_or(|&(_, prev)| prev != midi) {
                            points.push((notes[index].onset_sample, midi));
                        }
                    }
                }
                return Ok(match points.as_slice() {
                    [] => SignalTrack::Const(0.0),
                    &[(_, value)] => SignalTrack::Const(value),
                    _ => SignalTrack::Scalar(points),
                });
            }
            let track = self.build_track(
                signal,
                group,
                notes,
                gate_seconds,
                &self.degree_map,
                &is_rest,
                lane,
            )?;
            return Ok(SignalTrack::Degree {
                inner: Box::new(track),
                root: self.root,
                offsets: Arc::clone(&self.scale_offsets),
            });
        }
        let is_rest = |index: usize| self.pitch.has_rest_at(index, &self.pitch_map);
        match &self.pitch {
            SignalParam::Rest => Ok(SignalTrack::Const(0.0)),
            SignalParam::Expr(signal) => self.build_track(
                signal,
                group,
                notes,
                gate_seconds,
                &self.pitch_map,
                &is_rest,
                lane,
            ),
        }
    }

    fn build_transpose_track(
        &self,
        group: &[usize],
        notes: &[NoteValues],
        gate_seconds: f64,
        lane: usize,
    ) -> Result<SignalTrack> {
        let is_rest = |index: usize| self.transpose.has_rest_at(index, &self.transpose_map);
        match &self.transpose {
            SignalParam::Rest => Ok(SignalTrack::Const(0.0)),
            SignalParam::Expr(signal) => self.build_track(
                signal,
                group,
                notes,
                gate_seconds,
                &self.transpose_map,
                &is_rest,
                lane,
            ),
        }
    }

    fn build_amp_track(
        &self,
        group: &[usize],
        notes: &[NoteValues],
        gate_seconds: f64,
        lane: usize,
    ) -> Result<SignalTrack> {
        let is_rest = |index: usize| self.amp.has_rest_at(index, &self.amp_map);
        match &self.amp {
            SignalParam::Rest => Ok(SignalTrack::Const(0.0)),
            SignalParam::Expr(signal) => self.build_track(
                signal,
                group,
                notes,
                gate_seconds,
                &self.amp_map,
                &is_rest,
                lane,
            ),
        }
    }

    /// Compile a resolved signal into a per-voice runtime track.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn build_track(
        &self,
        signal: &ResolvedSignal,
        group: &[usize],
        notes: &[NoteValues],
        gate_seconds: f64,
        slot_map: &HashMap<String, SlotSeq>,
        is_rest: &dyn Fn(usize) -> bool,
        lane: usize,
    ) -> Result<SignalTrack> {
        Ok(match signal {
            ResolvedSignal::Num(value) => SignalTrack::Const(*value),
            ResolvedSignal::Chord(values) => {
                SignalTrack::Const(values.get(lane).copied().unwrap_or(0.0))
            }
            ResolvedSignal::Slot(name) => {
                let mut points = Vec::new();
                for &index in group {
                    if is_rest(index) {
                        continue;
                    }
                    let value = slot_map
                        .get(name)
                        .and_then(|seq| seq.value_at(index))
                        .and_then(|value| match value {
                            SlotValue::Scalar(number) => Some(*number),
                            SlotValue::Chord(values) => values.get(lane).copied(),
                            SlotValue::Dur(_, _) => None,
                        });
                    if let Some(value) = value {
                        if points.last().is_none_or(|&(_, prev)| prev != value) {
                            points.push((notes[index].onset_sample, value));
                        }
                    }
                }
                match points.as_slice() {
                    [] => SignalTrack::Const(0.0),
                    &[(_, value)] => SignalTrack::Const(value),
                    _ => SignalTrack::Scalar(points),
                }
            }
            ResolvedSignal::Env(recipe) => SignalTrack::Env(*recipe),
            ResolvedSignal::Lfo(recipe) => SignalTrack::Lfo(*recipe),
            ResolvedSignal::Ramp(recipe) => SignalTrack::Ramp(*recipe),
            ResolvedSignal::VoicePitch => SignalTrack::VoicePitch,
            ResolvedSignal::VoiceAmp => SignalTrack::VoiceAmp,
            ResolvedSignal::Tap { id, .. } => SignalTrack::Tap(*id),
            ResolvedSignal::Db(e) => SignalTrack::fold_db(self.build_track(
                e, group, notes, gate_seconds, slot_map, is_rest, lane,
            )?),
            ResolvedSignal::Slide {
                recipe,
                dir,
                target,
            } => {
                let mut targets = Vec::with_capacity(group.len());
                for &index in group {
                    if is_rest(index) {
                        targets.push(None);
                        continue;
                    }
                    // A slide target may be a chord: evaluate every lane and
                    // keep this voice's. A scalar target broadcasts to all lanes.
                    let resolve =
                        |name: &str| match slot_map.get(name).and_then(|seq| seq.value_at(index)) {
                            Some(SlotValue::Scalar(value)) => Some(vec![*value]),
                            Some(SlotValue::Chord(values)) => Some(values.clone()),
                            _ => None,
                        };
                    targets.push(match expr::eval_voices(target, self.line, &resolve)? {
                        None => None,
                        Some(values) if values.len() == 1 => Some(values[0]),
                        Some(values) => values.get(lane).copied(),
                    });
                }
                slide_track(
                    group,
                    notes,
                    *dir,
                    *recipe,
                    self.sample_rate,
                    self.line,
                    gate_seconds,
                    &targets,
                )?
            }
            ResolvedSignal::Neg(e) => self
                .build_track(e, group, notes, gate_seconds, slot_map, is_rest, lane)?
                .fold_neg(),
            ResolvedSignal::Add(a, b) => {
                let a = self.build_track(a, group, notes, gate_seconds, slot_map, is_rest, lane)?;
                let b = self.build_track(b, group, notes, gate_seconds, slot_map, is_rest, lane)?;
                a.fold_add(b)
            }
            ResolvedSignal::Sub(a, b) => {
                let a = self.build_track(a, group, notes, gate_seconds, slot_map, is_rest, lane)?;
                let b = self.build_track(b, group, notes, gate_seconds, slot_map, is_rest, lane)?;
                a.fold_sub(b)
            }
            ResolvedSignal::Mul(a, b) => {
                let a = self.build_track(a, group, notes, gate_seconds, slot_map, is_rest, lane)?;
                let b = self.build_track(b, group, notes, gate_seconds, slot_map, is_rest, lane)?;
                a.fold_mul(b)
            }
            ResolvedSignal::Div(a, b) => {
                let a = self.build_track(a, group, notes, gate_seconds, slot_map, is_rest, lane)?;
                let b = self.build_track(b, group, notes, gate_seconds, slot_map, is_rest, lane)?;
                a.fold_div(b)
            }
        })
    }
}
