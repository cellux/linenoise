//! Score evaluation: slot state, timing, sine synthesis and mixing.

use std::collections::HashMap;

use crate::error::{Error, Result};
use crate::expr::{self, Expr};
use crate::params::{self, PitchSpec, SeqKind, SlotSeq};
use crate::score::{self, Command, Statement};

/// The result of rendering a score.
#[derive(Debug)]
pub struct Render {
    /// Mono float samples in `[-1.0, 1.0]`.
    pub samples: Vec<f64>,
    pub sample_rate: u32,
    pub channels: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unit {
    Beats,
    Seconds,
}

struct Evaluator {
    slots: HashMap<String, String>,
    bpm: f64,
    step_value: f64,
    step_unit: Unit,
    sample_rate: u32,
    channels: u16,
    bits: u16,
    seen_music: bool,
    declared_sample_rate: bool,
    declared_channels: bool,
    declared_bits: bool,
    mix: Vec<f64>,
}

impl Evaluator {
    fn new() -> Self {
        Evaluator {
            slots: HashMap::new(),
            bpm: 120.0,
            step_value: 1.0,
            step_unit: Unit::Beats,
            sample_rate: 48000,
            channels: 2,
            bits: 16,
            seen_music: false,
            declared_sample_rate: false,
            declared_channels: false,
            declared_bits: false,
            mix: Vec::new(),
        }
    }

    fn exec(&mut self, statement: &Statement) -> Result<()> {
        match statement {
            Statement::Settings { line, assignments } => {
                for (name, value) in assignments {
                    self.apply_setting(name, value, *line)?;
                }
                Ok(())
            }
            Statement::Slot { name, value, .. } => {
                self.seen_music = true;
                self.slots.insert(name.clone(), value.clone());
                Ok(())
            }
            Statement::Command(command) => {
                self.seen_music = true;
                self.render_command(command)
            }
        }
    }

    fn apply_setting(&mut self, name: &str, value: &str, line: usize) -> Result<()> {
        match name {
            "bpm" => {
                let v = parse_number(value, line)?;
                if !(v.is_finite() && v > 0.0) {
                    return Err(Error::at(line, "bpm must be a finite positive number"));
                }
                self.bpm = v;
            }
            "step" => {
                let (v, unit) = parse_duration(value, line)?;
                if !(v.is_finite() && v > 0.0) {
                    return Err(Error::at(line, "step must be a finite positive duration"));
                }
                self.step_value = v;
                self.step_unit = unit;
            }
            "sr" => {
                self.check_top_level("sr", line)?;
                if self.declared_sample_rate {
                    return Err(Error::at(line, "sr may only be declared once"));
                }
                let v = parse_number(value, line)?;
                if !(v.is_finite() && v > 0.0 && v.fract() == 0.0 && v <= u32::MAX as f64) {
                    return Err(Error::at(line, "sr must be a positive integer"));
                }
                self.sample_rate = v as u32;
                self.declared_sample_rate = true;
            }
            "ch" => {
                self.check_top_level("ch", line)?;
                if self.declared_channels {
                    return Err(Error::at(line, "ch may only be declared once"));
                }
                let v = parse_number(value, line)?;
                if v != 1.0 && v != 2.0 {
                    return Err(Error::at(line, "ch must be 1 or 2"));
                }
                self.channels = v as u16;
                self.declared_channels = true;
            }
            "bits" => {
                self.check_top_level("bits", line)?;
                if self.declared_bits {
                    return Err(Error::at(line, "bits may only be declared once"));
                }
                let v = parse_number(value, line)?;
                if v != 16.0 {
                    return Err(Error::at(line, "only bits=16 is supported"));
                }
                self.bits = 16;
                self.declared_bits = true;
            }
            other => {
                return Err(Error::at(line, format!("unknown setting '{}'", other)));
            }
        }
        Ok(())
    }

    fn check_top_level(&self, name: &str, line: usize) -> Result<()> {
        if self.seen_music {
            return Err(Error::at(
                line,
                format!(
                    "'{}' must be declared before the first slot definition or command",
                    name
                ),
            ));
        }
        Ok(())
    }

    fn render_command(&mut self, command: &Command) -> Result<()> {
        let line = command.line;
        let mut pitch = PitchSpec::Expr {
            base: 69.0,
            offset: Expr::Num(0.0),
        };
        let mut amp = Expr::Num(1.0);
        let mut seen_pitch = false;
        let mut seen_amp = false;

        for (name, value) in &command.params {
            match name.as_str() {
                "pitch" => {
                    if seen_pitch {
                        return Err(Error::at(line, "duplicate 'pitch' parameter"));
                    }
                    pitch = params::parse_pitch(value, line)?;
                    seen_pitch = true;
                }
                "amp" => {
                    if seen_amp {
                        return Err(Error::at(line, "duplicate 'amp' parameter"));
                    }
                    amp = expr::parse_expr(value, line)?;
                    seen_amp = true;
                }
                other => {
                    return Err(Error::at(
                        line,
                        format!(
                            "unknown parameter '{}' for command '{}'",
                            other, command.name
                        ),
                    ));
                }
            }
        }

        let pitch_refs = match &pitch {
            PitchSpec::Rest => Vec::new(),
            PitchSpec::Expr { offset, .. } => offset.slots(),
        };
        let amp_refs = amp.slots();

        let pitch_map = self.resolve_slots(&command.prefix, &pitch_refs, SeqKind::Pitch, line)?;
        let amp_map = self.resolve_slots(&command.prefix, &amp_refs, SeqKind::Amp, line)?;

        let pitch_len = pitch_map.values().map(SlotSeq::len).max().unwrap_or(1);
        let amp_len = amp_map.values().map(SlotSeq::len).max().unwrap_or(1);
        let command_len = pitch_len.max(amp_len).max(1);

        let mut pitch_steps = Vec::with_capacity(command_len);
        for step in 0..command_len {
            let value = match &pitch {
                PitchSpec::Rest => None,
                PitchSpec::Expr { base, offset } => {
                    let resolve = |name: &str| pitch_map.get(name).and_then(|s| s.at(step));
                    expr::eval(offset, line, &resolve)?.map(|offset| base + offset)
                }
            };
            pitch_steps.push(value);
        }

        let mut amp_steps = Vec::with_capacity(command_len);
        for step in 0..command_len {
            let resolve = |name: &str| amp_map.get(name).and_then(|s| s.at(step));
            amp_steps.push(expr::eval(&amp, line, &resolve)?.unwrap_or(0.0));
        }

        let step_seconds = match self.step_unit {
            Unit::Beats => self.step_value * 60.0 / self.bpm,
            Unit::Seconds => self.step_value,
        };
        if !(step_seconds.is_finite() && step_seconds > 0.0) {
            return Err(Error::at(line, "invalid step duration"));
        }

        let samples_per_step = step_seconds * self.sample_rate as f64;
        let duration_samples = (command_len as f64 * samples_per_step).round();
        if !duration_samples.is_finite() || duration_samples < 0.0 {
            return Err(Error::at(line, "invalid command duration"));
        }
        let duration_samples = duration_samples as usize;

        if self.mix.len() < duration_samples {
            self.mix.resize(duration_samples, 0.0);
        }

        let boundaries: Vec<usize> = (0..=command_len)
            .map(|step| (step as f64 * samples_per_step).round() as usize)
            .collect();

        let sample_rate = self.sample_rate as f64;
        let mut phase = 0.0f64;
        let mut last_freq: Option<f64> = None;

        for step in 0..command_len {
            let start = boundaries[step];
            let end = boundaries[step + 1];
            match pitch_steps[step] {
                None => {
                    for _ in start..end {
                        if let Some(freq) = last_freq {
                            phase += freq / sample_rate;
                        }
                    }
                }
                Some(midi) => {
                    let freq = params::midi_to_freq(midi);
                    if !freq.is_finite() || freq < 0.0 {
                        return Err(Error::at(line, "pitch produced an invalid frequency"));
                    }
                    last_freq = Some(freq);
                    let gain = amp_steps[step];
                    for i in start..end {
                        self.mix[i] += (std::f64::consts::TAU * phase).sin() * gain;
                        phase += freq / sample_rate;
                    }
                }
            }
        }

        Ok(())
    }

    fn resolve_slots(
        &self,
        prefix: &str,
        references: &[String],
        kind: SeqKind,
        line: usize,
    ) -> Result<HashMap<String, SlotSeq>> {
        let mut map = HashMap::new();
        for reference in references {
            if map.contains_key(reference) {
                continue;
            }
            let full = format!("{}{}", prefix, reference);
            if !crate::util::is_slot_name(&full) {
                return Err(Error::at(line, format!("invalid slot name '{}'", full)));
            }
            let value = self
                .slots
                .get(&full)
                .ok_or_else(|| Error::at(line, format!("undefined slot '{}'", full)))?;
            let sequence = params::parse_slot_seq(value, kind, line)?;
            map.insert(reference.clone(), sequence);
        }
        Ok(map)
    }

    fn finish(self) -> Result<Render> {
        for (index, sample) in self.mix.iter().enumerate() {
            if !sample.is_finite() || *sample < -1.0 || *sample > 1.0 {
                return Err(Error::new(format!(
                    "mix sample {} is out of range ({})",
                    index, sample
                )));
            }
        }
        Ok(Render {
            samples: self.mix,
            sample_rate: self.sample_rate,
            channels: self.channels,
        })
    }
}

fn parse_number(value: &str, line: usize) -> Result<f64> {
    let expr = expr::parse_expr(value, line)?;
    if !expr.slots().is_empty() {
        return Err(Error::at(
            line,
            "slot references are not allowed in settings",
        ));
    }
    expr::eval(&expr, line, &|_| None)?.ok_or_else(|| Error::at(line, "invalid numeric expression"))
}

fn parse_duration(value: &str, line: usize) -> Result<(f64, Unit)> {
    if let Some(number) = value.strip_suffix('b') {
        Ok((parse_number(number, line)?, Unit::Beats))
    } else if let Some(number) = value.strip_suffix('s') {
        Ok((parse_number(number, line)?, Unit::Seconds))
    } else {
        Err(Error::at(
            line,
            "duration must end with 'b' (beats) or 's' (seconds)",
        ))
    }
}

/// Parse and render a complete source file.
pub fn render(source: &str) -> Result<Render> {
    let statements = score::parse(source)?;
    let mut evaluator = Evaluator::new();
    for statement in &statements {
        evaluator.exec(statement)?;
    }
    evaluator.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render_ok(source: &str) -> Render {
        render(source).unwrap()
    }

    #[test]
    fn example_renders_four_seconds_of_stereo() {
        let render = render_ok("bpm=120 step=1b\n\n0: 01234567\n: sine pitch=C4+$0\n");
        assert_eq!(render.sample_rate, 48000);
        assert_eq!(render.channels, 2);
        // 8 steps of 0.5s at 48 kHz.
        assert_eq!(render.samples.len(), 192_000);
        // First sample is sin(0) = 0.
        assert_eq!(render.samples[0], 0.0);
    }

    #[test]
    fn slot_free_command_is_one_step() {
        let render = render_ok("bpm=120 step=1b\n: sine\n");
        // 1 step of 0.5s at 48 kHz.
        assert_eq!(render.samples.len(), 24_000);
    }

    #[test]
    fn later_bpm_changes_affect_later_commands() {
        let render = render_ok("step=1b bpm=60\n: sine amp=0.25\nbpm=120\n: sine amp=0.25\n");
        // First command: 1 second. Second: 0.5 second. Mix length is the max.
        assert_eq!(render.samples.len(), 48_000);
    }

    #[test]
    fn amp_sequence_scales() {
        let render = render_ok("bpm=120 step=1b sr=8\n0: z0\n: sine amp=$0\n");
        // 2 steps of 0.5s at 8 Hz = 8 samples.
        assert_eq!(render.samples.len(), 8);
    }

    #[test]
    fn undefined_slot_is_an_error() {
        let err = render(": sine pitch=C4+$0\n").unwrap_err();
        assert_eq!(err.line, Some(1));
    }

    #[test]
    fn uppercase_is_rejected() {
        // Uppercase slot values are not valid sequence characters.
        assert!(render("0: A\n: sine pitch=C4+$0\n").is_err());
        // Uppercase slot references are not valid.
        assert!(render("0: 1\n: sine pitch=C4+$A\n").is_err());
        // A glued prefix is not accepted.
        assert!(render("0: 1\n:0sine pitch=C4+$0\n").is_err());
    }

    #[test]
    fn out_of_range_mix_is_rejected() {
        let err = render("bpm=120 step=1b\n: sine amp=2\n").unwrap_err();
        assert!(err.message.contains("out of range"));
    }

    #[test]
    fn settings_after_music_are_rejected() {
        let err = render(": sine\nsr=8000\n").unwrap_err();
        assert_eq!(err.line, Some(2));
    }

    #[test]
    fn duplicate_output_settings_are_rejected() {
        assert!(render("sr=8000 sr=8000\n: sine\n").is_err());
        assert!(render("ch=1 ch=2\n: sine\n").is_err());
        assert!(render("bits=16 bits=16\n: sine\n").is_err());
    }

    #[test]
    fn prefix_resolution() {
        let render = render_ok("bpm=120 step=1b sr=8\n123c: 00\n:123 sine pitch=C4+$c\n");
        assert_eq!(render.samples.len(), 8);
    }

    #[test]
    fn rest_before_first_pitch_stays_at_zero_phase() {
        let render = render_ok("bpm=120 step=1b sr=4\n0: .0\n: sine pitch=C4+$0\n");
        // Step 0 is a rest: silence. Step 1 starts from phase 0, so first
        // sample of step 1 is sin(0) = 0.
        assert_eq!(render.samples.len(), 4);
        assert_eq!(render.samples[0], 0.0);
        assert_eq!(render.samples[2], 0.0);
    }

    #[test]
    fn mono_is_selected_by_channel_setting() {
        let render = render_ok("ch=1\n: sine\n");
        assert_eq!(render.channels, 1);
    }

    #[test]
    fn constant_rest_is_silent() {
        let render = render_ok("bpm=120 step=1b sr=8\n: sine pitch=.\n");
        assert_eq!(render.samples.len(), 4);
        assert!(render.samples.iter().all(|&s| s == 0.0));
    }

    #[test]
    fn longest_sequence_sets_length() {
        let render =
            render_ok("bpm=120 step=1b sr=8\n0: 01234567\n1: z0\n: sine pitch=C4+$0 amp=$1\n");
        // Pitch is 8 steps, amp 2; the command is 8 steps of 4 samples.
        assert_eq!(render.samples.len(), 32);
    }

    #[test]
    fn amp_expression_is_evaluated_per_step() {
        let render = render_ok("bpm=120 step=1b sr=8\n0: z0\n: sine amp=$0/2\n");
        assert_eq!(render.samples.len(), 8);
        // Step 0 has amp 0.5, step 1 has amp 0.0.
        assert!(render.samples[4..8].iter().all(|&s| s == 0.0));
    }

    #[test]
    fn accidentals_and_midi_bases_agree() {
        let sharp = render_ok("bpm=120 step=1b sr=8\n: sine pitch=C#4 amp=0.5\n");
        let flat = render_ok("bpm=120 step=1b sr=8\n: sine pitch=Db4 amp=0.5\n");
        let midi = render_ok("bpm=120 step=1b sr=8\n: sine pitch=61 amp=0.5\n");
        assert_eq!(sharp.samples, flat.samples);
        assert_eq!(sharp.samples, midi.samples);
    }

    #[test]
    fn boundaries_are_rounded_absolutely() {
        // 0.5 s at 3 Hz is 1.5 samples per step; two steps round to 3 samples.
        let render = render_ok("bpm=120 step=1b sr=3\n0: 00\n: sine pitch=C4+$0 amp=0.5\n");
        assert_eq!(render.samples.len(), 3);
    }

    #[test]
    fn invalid_settings_are_rejected() {
        assert!(render("bpm=0\n: sine\n").is_err());
        assert!(render("bpm=-1\n: sine\n").is_err());
        assert!(render("step=0b\n: sine\n").is_err());
        assert!(render("step=1\n: sine\n").is_err());
        assert!(render("sr=0\n: sine\n").is_err());
        assert!(render("ch=3\n: sine\n").is_err());
        assert!(render("bits=8\n: sine\n").is_err());
        assert!(render("unknown=1\n: sine\n").is_err());
    }

    #[test]
    fn seconds_step_is_independent_of_bpm() {
        let a = render_ok("bpm=60 step=1s sr=8\n: sine amp=0.5\n");
        let b = render_ok("bpm=240 step=1s sr=8\n: sine amp=0.5\n");
        assert_eq!(a.samples.len(), 8);
        assert_eq!(b.samples.len(), 8);
    }
}
