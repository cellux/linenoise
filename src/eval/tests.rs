use super::*;

/// Render, defaulting to mono so frame-count assertions stay simple. Tests
/// that specifically exercise stereo use `render` directly.
fn render_ok(source: &str) -> Render {
    let has_channels = source
        .split_whitespace()
        .any(|token| token.starts_with("ch="));
    if has_channels {
        render(source).unwrap()
    } else {
        render(&format!("ch=1\n{source}")).unwrap()
    }
}

fn assert_selection(source: &str, expected: &str) {
    let selected = render(source).unwrap();
    let plain = render(expected).unwrap();
    assert_eq!(selected.samples, plain.samples);
    assert_eq!(selected.sample_rate, plain.sample_rate);
    assert_eq!(selected.channels, plain.channels);
}

// --- Basic timing ---

#[test]
fn example_renders_four_seconds_of_stereo() {
    let render = render("bpm=120 step=1b\n\n&0: 01234567\n: osc pitch=C4+&0\n").unwrap();
    assert_eq!(render.sample_rate, 48000);
    assert_eq!(render.channels, 2);
    // Interleaved `[L, R]` samples: 4 seconds of 48 kHz stereo.
    assert_eq!(render.samples.len(), 384_000);
    assert_eq!(render.samples[0], 0.0);
    // `: osc` writes the same value to both channels.
    assert_eq!(render.samples[0], render.samples[1]);
}

#[test]
fn slot_free_command_is_one_step() {
    let render = render_ok("bpm=120 step=1b\n: osc\n");
    assert_eq!(render.samples.len(), 24_000);
}

#[test]
fn step_is_absolute_and_sequence_backed() {
    // Two notes, steps 1 and 2 beats at 120 bpm = 0.5 s and 1 s.
    let render = render_ok("bpm=120 sr=8\n&s: 12\n: osc step=&s*1b amp=0.5\n");
    // 1.5 s of logical time = 12 samples at 8 Hz.
    assert_eq!(render.samples.len(), 12);
}

#[test]
fn dur_defaults_dynamically_to_step() {
    let plain = render_ok("bpm=120 step=1b sr=8\n&0: 0123\n: osc pitch=C4+&0 amp=0.5\n");
    let explicit =
        render_ok("bpm=120 step=1b sr=8\n&0: 0123\n: osc pitch=C4+&0 dur=$step amp=0.5\n");
    assert_eq!(plain.samples, explicit.samples);
    assert_eq!(plain.samples.len(), 16);
}

#[test]
fn dur_is_absolute_not_onset_spacing() {
    // Two notes at 0.5 s steps, each released after 0.25 s. The pattern is
    // still 1 s of logical time (8 samples at 8 Hz).
    let render = render_ok("bpm=120 step=1b sr=8\n&0: 01\n: osc pitch=C4+&0 dur=0.25s amp=0.5\n");
    assert_eq!(render.samples.len(), 8);
}

#[test]
fn dur_must_carry_a_unit() {
    assert!(render("bpm=120 step=1b sr=8\n: osc dur=2 amp=0.5\n").is_err());
    assert!(render("bpm=120 step=1b sr=8\n: osc dur=0s amp=0.5\n").is_err());
    assert!(render("bpm=120 step=1b sr=8\n: osc dur=-1s amp=0.5\n").is_err());
}

#[test]
fn logical_duration_is_the_sum_of_steps() {
    // Steps 1,2,3 beats at 120 bpm = 0.5, 1, 1.5 s: 3 s at 8 Hz = 24.
    let render = render_ok("bpm=120 sr=8\n&s: 123\n: osc step=&s*1b amp=0.5\n");
    assert_eq!(render.samples.len(), 24);
}

#[test]
fn duration_expressions_are_typed() {
    assert!(render("bpm=120 sr=8\n: osc step=1b*1b amp=0.5\n").is_err());
    assert!(render("bpm=120 sr=8\n: osc step=1 amp=0.5\n").is_err());
    assert!(render("bpm=120 sr=8\n: osc step=1b+1b amp=0.5\n").is_ok());
    assert!(render("bpm=120 sr=8\n: osc step=$step/2 amp=0.5\n").is_ok());
}

// --- Voices and ties ---

#[test]
fn untied_notes_restart_phase() {
    let untied = render_ok("bpm=120 step=1b sr=8\n&0: 012\n: osc pitch=C4+&0 amp=0.5\n");
    let tied =
        render_ok("bpm=120 step=1b sr=8\n&0: 012\n&t: 011\n: osc pitch=C4+&0 tie=&t amp=0.5\n");
    // Same pitches and length, but the tied voice keeps one phase.
    assert_eq!(untied.samples.len(), tied.samples.len());
    assert_ne!(untied.samples[4..8], tied.samples[4..8]);
}

#[test]
fn tied_first_note_is_an_error() {
    let err = render("bpm=120 step=1b sr=8\n: osc tie=1\n").unwrap_err();
    assert_eq!(err.line, Some(2));
    assert!(err.message.contains("tied"));
}

#[test]
fn tie_after_an_untied_rest_is_an_error() {
    let err =
        render("bpm=120 step=1b sr=8\n&0: .1\n&t: 11\n: osc pitch=C4+&0 tie=&t\n").unwrap_err();
    assert!(err.message.contains("tied"), "{}", err.message);
}

#[test]
fn tie_uses_base36_truthiness_and_rejects_dot() {
    // Only `0` is false; `a` and `1` are true.
    assert!(render("bpm=120 step=1b sr=8\n&0: 01\n&t: 0a\n: osc pitch=C4+&0 tie=&t\n").is_ok());
    assert!(render("bpm=120 step=1b sr=8\n: osc tie=.\n").is_err());
}

#[test]
fn tied_rest_holds_the_preceding_pitch() {
    let held =
        render_ok("bpm=120 step=1b sr=8\n&0: 0.2\n&t: 011\n: osc pitch=C4+&0 tie=&t amp=0.5\n");
    let explicit =
        render_ok("bpm=120 step=1b sr=8\n&0: 002\n&t: 011\n: osc pitch=C4+&0 tie=&t amp=0.5\n");
    assert_eq!(held.samples, explicit.samples);
}

#[test]
fn tie_group_releases_at_the_final_note() {
    // Earlier tied durations are ignored: a 35-beat first duration does not
    // lengthen the voice, which releases 1 beat after the final onset
    // (1.5 s at 8 Hz = 12 samples).
    let render = render_ok(
        "bpm=120 step=1b sr=8\n&0: 012\n&t: 011\n&d: z11\n: osc pitch=C4+&0 tie=&t dur=1b*&d amp=0.5\n",
    );
    assert_eq!(render.samples.len(), 12);
}

#[test]
fn untied_rest_leaves_older_voices_untouched() {
    // Voice one releases at 1 s; the rest at 0.5 s must not stop it, and the
    // following untied note starts its own voice.
    let render = render_ok(
        "bpm=120 step=1b sr=8\n&0: 0.1\n&t: 00\n: osc pitch=C4+&0 tie=&t dur=1s amp=0.5\n",
    );
    assert_eq!(render.samples.len(), 16);
    assert!(render.samples[4..8].iter().any(|&s| s != 0.0));
}

#[test]
fn overlapping_voices_extend_the_buffer() {
    // Two untied notes, each with a 1 s duration, 0.5 s apart: the second
    // voice releases at 1.5 s (12 samples at 8 Hz).
    let render = render_ok("bpm=120 step=1b sr=8\n&0: 01\n: osc pitch=C4+&0 dur=1s amp=0.5\n");
    assert_eq!(render.samples.len(), 12);
}

// --- Slot barlines and sustain ---

#[test]
fn slot_barlines_and_whitespace_are_visual_only() {
    let plain = render_ok("bpm=120 step=1b sr=8\n&0: 0123\n: osc pitch=C4+&0 amp=0.5\n");
    for source in [
        "bpm=120 step=1b sr=8\n&0: | 0 1 2 3 |\n: osc pitch=C4+&0 amp=0.5\n",
        "bpm=120 step=1b sr=8\n&0: 0|1|2|3\n: osc pitch=C4+&0 amp=0.5\n",
        "bpm=120 step=1b sr=8\n&0: | 0 1 | | 2 3 |\n: osc pitch=C4+&0 amp=0.5\n",
    ] {
        assert_eq!(render_ok(source).samples, plain.samples, "{source}");
    }
}

#[test]
fn double_barline_holds_the_final_value() {
    // `&v` makes the command three steps long; `01||` holds `1` on step 2
    // instead of cycling back to `0`.
    let holding =
        render_ok("bpm=120 step=1b sr=8\n&0: 01||\n&v: 111\n: osc pitch=C4+&0 amp=&v*0.1\n");
    let explicit =
        render_ok("bpm=120 step=1b sr=8\n&0: 011\n&v: 111\n: osc pitch=C4+&0 amp=&v*0.1\n");
    let cycling =
        render_ok("bpm=120 step=1b sr=8\n&0: 01\n&v: 111\n: osc pitch=C4+&0 amp=&v*0.1\n");
    assert_eq!(holding.samples, explicit.samples);
    assert_ne!(holding.samples, cycling.samples);
    assert_eq!(holding.samples.len(), 12);
}

#[test]
fn auto_tie_sustain_matches_explicit_tie() {
    let explicit =
        render_ok("bpm=120 step=1b sr=8\n&0: 002\n&t: 010\n: osc pitch=C4+&0 tie=&t amp=0.5\n");
    let auto = render_ok("bpm=120 step=1b sr=8\n&0: 0-2\n: osc pitch=C4+&0 amp=0.5\n");
    assert_eq!(explicit.samples, auto.samples);
}

#[test]
fn sustain_in_non_pitch_slots_does_not_tie() {
    // `-` in `amp` repeats the previous value but must not create a voice tie.
    let held = render_ok("bpm=120 step=1b sr=8\n&a: 0-2\n: osc pitch=C4+&a amp=&a*0.1\n");
    let plain = render_ok("bpm=120 step=1b sr=8\n&a: 002\n: osc pitch=C4+&a amp=&a*0.1\n");
    assert_eq!(held.samples, plain.samples);
}

#[test]
fn sustain_after_a_rest_in_another_slot_cuts_the_note() {
    // The rest in `&b` wins over the auto-tie from `&a`; no phantom held note.
    let sustained =
        render_ok("bpm=120 step=1b sr=8\n&a: 0-\n&b: 0.\n: osc pitch=C4+&a+&b amp=0.5\n");
    let plain = render_ok("bpm=120 step=1b sr=8\n&a: 00\n&b: 0.\n: osc pitch=C4+&a+&b amp=0.5\n");
    assert_eq!(sustained.samples, plain.samples);
}

#[test]
fn sustain_after_a_preceding_rest_starts_a_fresh_note() {
    // Step 0 rests overall (`&b: .`), step 1 has a sustain in `&a` but no
    // active voice: it must start fresh rather than erroring on an orphan tie.
    let render = render_ok("bpm=120 step=1b sr=8\n&a: 0-\n&b: .0\n: osc pitch=C4+&a+&b amp=0.5\n");
    let plain = render_ok("bpm=120 step=1b sr=8\n&a: 00\n&b: .0\n: osc pitch=C4+&a+&b amp=0.5\n");
    assert_eq!(render.samples, plain.samples);
}

#[test]
fn explicit_tie_after_a_rest_still_errors() {
    let err = render("bpm=120 step=1b sr=8\n&0: .1\n&t: 11\n: osc pitch=C4+&0 tie=&t\n");
    assert!(err.is_err());
}

#[test]
fn sustain_errors_are_reported() {
    assert!(render("bpm=120 step=1b sr=8\n&0: -01\n: osc pitch=C4+&0\n").is_err());
    assert!(render("bpm=120 step=1b sr=8\n&0: 0.-1\n: osc pitch=C4+&0\n").is_err());
    assert!(render("bpm=120 step=1b sr=8\n&0: 01||2\n: osc pitch=C4+&0\n").is_err());
    assert!(render("bpm=120 step=1b sr=8\n&0: 01|||\n: osc pitch=C4+&0\n").is_err());
}

// --- Array slots ---

#[test]
fn array_slots_work_in_step_and_dur() {
    // Typed duration arrays resolve beat units through the command bpm.
    let render = render_ok(
        "bpm=120 sr=8\n&n: [0 1]\n&s: [1b 2b]\n&d: [0.5b 250ms]\n: osc pitch=C4+&n amp=0.5 step=&s dur=&d\n",
    );
    // Logical time is 1b + 2b = 1.5 s = 12 samples at 8 Hz.
    assert_eq!(render.samples.len(), 12);
}

#[test]
fn array_duration_slots_work_in_dsp_duration_mods() {
    let render = render_ok(
        "bpm=120 step=1b sr=8000 ch=2\n&d: [1/8b 1/4b]\necho:\nosc pitch=$pitch\ndelay time=&d feedback=0.3 mix=0.5\ngain level=$amp\n\n: echo pitch=C4 amp=0.2\n",
    );
    assert!(!render.samples.is_empty());
}

#[test]
fn array_amp_slots_are_direct_linear_values() {
    let array = render_ok("bpm=120 step=1b sr=8\n&v: [0.5 1]\n: osc pitch=C4 amp=&v\n");
    let inline = render_ok("bpm=120 step=1b sr=8\n: osc pitch=C4 amp=0.5\n");
    assert_eq!(array.samples[..4], inline.samples[..4]);
}

#[test]
fn array_pitch_slots_accept_notes_rests_and_sustains() {
    let array = render_ok("bpm=120 step=1b sr=8\n&b: [D2 . . F2 -]\n: osc pitch=&b amp=0.5\n");
    assert_eq!(array.samples.len(), 20);
}

#[test]
fn array_slot_errors_are_reported() {
    for source in [
        "bpm=120 step=1b sr=8\n&p: [0 1\n: osc pitch=C4+&p\n",
        "bpm=120 step=1b sr=8\n&p: [0 1] [2]\n: osc pitch=C4+&p\n",
        "bpm=120 step=1b sr=8\n&p: []\n: osc pitch=C4+&p\n",
        "bpm=120 step=1b sr=8\n&d: [1/2]\n: osc dur=&d\n",
        "bpm=120 step=1b sr=8\n&d: [-1ms]\n: osc dur=&d\n",
    ] {
        assert!(render(source).is_err(), "{source}");
    }
}

// --- Polyphonic chords ---

#[test]
fn inline_chords_spawn_multiple_voices() {
    let chord = render_ok("bpm=120 step=1b sr=8\n: osc pitch=C3,E3,G3 amp=0.3\n");
    let single = render_ok("bpm=120 step=1b sr=8\n: osc pitch=C3 amp=0.3\n");
    assert_eq!(chord.samples.len(), single.samples.len());
    assert_ne!(chord.samples, single.samples);
    // Exactly three independent voices phase-decorrelate.
    assert!(chord.samples.iter().any(|&sample| sample != 0.0));
}

#[test]
fn named_chords_expand_to_their_voices() {
    let named = render_ok("bpm=120 step=1b sr=8\n: osc pitch=C3:m9 amp=0.2\n");
    let expanded = render_ok("bpm=120 step=1b sr=8\n: osc pitch=C3,Eb3,G3,Bb3,D4 amp=0.2\n");
    assert_eq!(named.samples, expanded.samples);
}

#[test]
fn arithmetic_and_slides_broadcast_over_a_chord() {
    // `Chord + 12` transposes every voice.
    let transposed = render_ok("bpm=120 step=1b sr=8\n: osc pitch=C3,E3,G3+12 amp=0.2\n");
    let played = render_ok("bpm=120 step=1b sr=8\n: osc pitch=C4,E4,G4 amp=0.2\n");
    assert_eq!(transposed.samples, played.samples);
}

#[test]
fn chord_slots_hold_all_lanes_and_tie() {
    // Four steps of a sustained three-note chord (2 s at 8 Hz = 16 samples).
    let held = render_ok(
        "bpm=120 step=1b sr=8\n&p: [C3,E3,G3 - - -]\n&v: 1111\n: osc pitch=&p amp=&v*0.1\n",
    );
    assert_eq!(held.samples.len(), 16);
    // An explicit `tie=1` tied rest on a chord holds all three lanes.
    let tied_rest = render_ok(
        "bpm=120 step=1b sr=8\n&p: [C3,E3,G3 .]\n&t: 01\n: osc pitch=&p tie=&t amp=0.2\n",
    );
    assert_eq!(tied_rest.samples.len(), 8);
}

#[test]
fn mixed_untied_single_and_chord_steps() {
    let mixed = render_ok("bpm=120 step=1b sr=8\n&p: [E2 E2,B2]\n: osc pitch=&p amp=0.3\n");
    assert_eq!(mixed.samples.len(), 8);
}

#[test]
fn repeating_the_same_chord_slot_broadcasts_lane_by_lane() {
    let repeated = render_ok("bpm=120 step=1b sr=8\n&c: [C3,E3]\n: osc pitch=&c*2 amp=0.2\n");
    let played = render_ok("bpm=120 step=1b sr=8\n: osc pitch=96,104 amp=0.2\n");
    assert_eq!(repeated.samples, played.samples);
}

#[test]
fn degree_chords_expand() {
    let chord = render_ok("bpm=120 step=1b sr=8\n: osc degree=0,2,4 amp=0.2\n");
    let single = render_ok("bpm=120 step=1b sr=8\n: osc degree=0 amp=0.2\n");
    assert_eq!(chord.samples.len(), single.samples.len());
    assert_ne!(chord.samples, single.samples);
}

#[test]
fn chord_errors_are_reported() {
    for source in [
        // Two distinct chord sources.
        "bpm=120 step=1b sr=8\n&c1: [C3,E3]\n&c2: [G3,B3]\n: osc pitch=&c1+&c2\n",
        "bpm=120 step=1b sr=8\n&c1: [C3,E3]\n: osc pitch=C3:m+&c1\n",
        // Tying chords of differing arity.
        "bpm=120 step=1b sr=8\n&p: [C3,E3,G3 C3,E3,G3,B3]\n&t: 01\n: osc pitch=&p tie=&t\n",
        // Chords are monophonic-context errors in block DSP parameters.
        "bpm=120 step=1b sr=8\nblk:\nosc pitch=C3:m9\n\n: blk\n",
        "bpm=120 step=1b sr=8\nblk:\ncomb pitch=C3,E3\n\n: blk\n",
        "bpm=120 step=1b sr=8\n: osc amp=C3,E3\n",
        // Trailing/leading/empty elements.
        "bpm=120 step=1b sr=8\n: osc pitch=C3,\n",
        "bpm=120 step=1b sr=8\n: osc pitch=,C3\n",
        "bpm=120 step=1b sr=8\n: osc pitch=C3,,E3\n",
    ] {
        assert!(render(source).is_err(), "{source}");
    }
}

#[test]
fn chord_arity_error_mentions_the_conflict() {
    let err =
        render("bpm=120 step=1b sr=8\n&p: [C3,E3,G3 C3,E3,G3,B3]\n&t: 01\n: osc pitch=&p tie=&t\n")
            .unwrap_err();
    assert!(
        err.message.contains("different note counts"),
        "{}",
        err.message
    );
}

// --- Pattern blocks and repeat ---

#[test]
fn repeat_duplicates_the_pattern() {
    let repeated = render_ok("bpm=120 step=1b sr=8\n: osc pitch=C4 amp=0.5\nrepeat 3\n");
    let explicit = render_ok(
        "bpm=120 step=1b sr=8\n: osc pitch=C4 amp=0.5\n\n: osc pitch=C4 amp=0.5\n\n: osc pitch=C4 amp=0.5\n",
    );
    assert_eq!(repeated.samples, explicit.samples);
    assert_eq!(repeated.samples.len(), 12);
}

#[test]
fn pattern_blocks_expand_and_repeat_together() {
    let expanded = render_ok(
        "bpm=120 step=1b sr=8\n%riff:\n: osc pitch=C4 amp=0.5\n\n: %riff\n: %riff\nrepeat 2\n",
    );
    // The two calls overlap in one 0.5 s pattern; `repeat 2` adds a second.
    assert_eq!(expanded.samples.len(), 8);
}

#[test]
fn pattern_call_overrides_inherit_into_inner_commands() {
    let call = render_ok(
        "bpm=120 step=1b sr=8\n%riff:\n: osc pitch=$note amp=$level\n\n: %riff note=C4 level=0.5\n",
    );
    let explicit = render_ok("bpm=120 step=1b sr=8\n: osc pitch=C4 amp=0.5\n");
    assert_eq!(call.samples, explicit.samples);
}

#[test]
fn nested_pattern_calls_inherit_then_shadow_overrides() {
    let nested = render_ok(
        "bpm=120 step=1b sr=8\n%inner:\n: osc pitch=$note amp=0.5\n\n%outer:\n: %inner\n\n: %outer note=C4\n",
    );
    let explicit = render_ok("bpm=120 step=1b sr=8\n: osc pitch=C4 amp=0.5\n");
    assert_eq!(nested.samples, explicit.samples);
}

#[test]
fn pattern_and_repeat_errors_are_reported() {
    for source in [
        // repeat outside a pattern
        "bpm=120 step=1b sr=8\nrepeat 2\n",
        // out-of-range or non-integer counts
        "bpm=120 step=1b sr=8\n: osc\nrepeat 0\n",
        "bpm=120 step=1b sr=8\n: osc\nrepeat 1.5\n",
        "bpm=120 step=1b sr=8\n: osc\nrepeat 10001\n",
        // a statement after repeat without a separator
        "bpm=120 step=1b sr=8\n: osc\nrepeat 2\n: osc\n",
        // undefined and cyclic blocks
        "bpm=120 step=1b sr=8\n: %missing\n",
        "bpm=120 step=1b sr=8\n%a:\n: %b\n\n%b:\n: %a\n\n: %a\n",
        // rejected override keys
        "bpm=120 step=1b sr=8\n%a:\n: osc\n\n: %a sr=8000\n",
        "bpm=120 step=1b sr=8\n%a:\n: osc\n\n: %a pitch=C4\n",
        "bpm=120 step=1b sr=8\n%a:\n: osc\n\n: %a tie=1\n",
        "bpm=120 step=1b sr=8\n%a:\n: osc\n\n: %a dup=1 dup=2\n",
        "bpm=120 step=1b sr=8\n%a:\n: osc\n\n: %a >>@master\n",
    ] {
        assert!(render(source).is_err(), "{source}");
    }
}

// --- Pattern-sync LFOs and ramps ---

#[test]
fn lfo_sync_pattern_resets_each_pattern() {
    let pattern_sync = render_ok(
        "bpm=120 step=1b sr=8000\n~l: lfo shape=sine rate=2 sync=pattern\nblk:\nosc pitch=C4 amp=0.5\ngain level=0.5+~l*0.2\n\n: blk\n\n: blk\n",
    );
    let n = pattern_sync.samples.len() / 2;
    assert_eq!(pattern_sync.samples[..n], pattern_sync.samples[n..n * 2]);

    let free = render_ok(
        "bpm=120 step=1b sr=8000\n~l: lfo shape=sine rate=2 sync=free\nblk:\nosc pitch=C4 amp=0.5\ngain level=0.5+~l*0.2\n\n: blk\n\n: blk\n",
    );
    assert_ne!(free.samples[..n], free.samples[n..n * 2]);
}

#[test]
fn lfo_sync_pattern_resets_across_repeat() {
    let repeated = render_ok(
        "bpm=120 step=1b sr=8000\n~l: lfo shape=sine rate=2 sync=pattern\nblk:\nosc pitch=C4 amp=0.5\ngain level=0.5+~l*0.2\n\n: blk\nrepeat 2\n",
    );
    let n = repeated.samples.len() / 2;
    assert_eq!(repeated.samples[..n], repeated.samples[n..n * 2]);
}

#[test]
fn ramp_signal_renders_pre_and_post_bus() {
    let pre = render_ok(
        "bpm=120 step=1b sr=8000\n~r: ramp dur=0.5s from=0 to=1 sync=pattern\nblk:\nosc pitch=C4 amp=0.5\ngain level=~r+0.1\n\n: blk\n",
    );
    assert!(!pre.samples.is_empty());

    let post = render_ok(
        "bpm=120 step=1b sr=8000 ch=2\n~r: ramp dur=0.2s from=0 to=1 sync=free\nblk:\nosc pitch=C4 amp=0.3\nbus tail=0s\ngain level=~r\n\n: blk\n",
    );
    assert!(!post.samples.is_empty());
    let late_peak = post.samples[post.samples.len() / 2..]
        .iter()
        .fold(0.0f64, |m, s| m.max(s.abs()));
    assert!(
        late_peak > 0.2,
        "post-bus ramp must actually ramp up to 1.0 (late_peak={late_peak})"
    );

    // Score-level `@bus:` blocks also evaluate `ramp` tracks.
    let bus_ramp = render_ok(
        "bpm=120 step=1b sr=8000 ch=2\n~r: ramp dur=0.2s from=0 to=1 sync=free\n@master:\ngain level=~r\n\n: osc pitch=C4 amp=0.3\n",
    );
    let bus_late_peak = bus_ramp.samples[bus_ramp.samples.len() / 2..]
        .iter()
        .fold(0.0f64, |m, s| m.max(s.abs()));
    assert!(
        bus_late_peak > 0.2,
        "score bus ramp must actually ramp up to 1.0 (bus_late_peak={bus_late_peak})"
    );
}

#[test]
fn slide_spans_across_inline_sustain_steps() {
    // At 120 BPM, `step=1/4b` is 0.125 s; 4 steps (`C4 - - -`) span 0.5 s.
    // A 0.3 s arriving or departing slide exceeds a single step (0.125 s) but
    // fits comfortably inside the 0.5 s sustained span.
    let arriving = render_ok(&format!(
        "bpm=120 step=1/4b sr=1000\n~sl: slide dur=0.3s:lin\n{PROBE_BLOCK}&p: [C4 - - - G4 - - -]\n&t: 0000 1000\n: probe pitch=~sl<&p tie=&t\n"
    ));
    assert_eq!(arriving.samples.len(), 1000);
    // Still at C4 (60) at 0.1 s before the 0.3 s arriving slide starts at 0.2 s.
    assert_close(arriving.samples[100], 0.60);
    // Halfway through the arriving slide (0.35 s): midway between 60 and 67.
    assert_close(arriving.samples[350], 0.635);
    // Arrived at G4 (67) by 0.5 s and held through the sustain.
    assert_close(arriving.samples[500], 0.67);
    assert_close(arriving.samples[999], 0.67);

    let departing = render_ok(&format!(
        "bpm=120 step=1/4b sr=1000\n~sl: slide dur=0.3s:lin\n{PROBE_BLOCK}&p: [C4 - - - G4 - - -]\n&t: 0000 1000\n: probe pitch=~sl>&p tie=&t\n"
    ));
    assert_eq!(departing.samples.len(), 1000);
    // Held at C4 until 0.5 s, then departs over 0.5 s..0.8 s.
    assert_close(departing.samples[499], 0.60);
    assert_close(departing.samples[650], 0.635);
    assert_close(departing.samples[850], 0.67);
}

#[test]
fn division_by_zero_over_chord_or_rest_slot_fails_eagerly() {
    let chord_err =
        render("bpm=120 step=1b sr=8\n&ch: [C3:m]\n: osc pitch=&ch/0 transpose=.\n").unwrap_err();
    assert!(
        chord_err.message.contains("division by zero"),
        "{}",
        chord_err.message
    );
    let rest_err = render("bpm=120 step=1b sr=8\n&r: .\n: osc pitch=&r/0\n").unwrap_err();
    assert!(
        rest_err.message.contains("division by zero"),
        "{}",
        rest_err.message
    );
}

#[test]
fn ramp_errors_are_reported() {
    for source in [
        "bpm=120 step=1b sr=8000\n~r: ramp from=0 to=1\n: osc amp=~r\n",
        "bpm=120 step=1b sr=8000\n~r: ramp dur=0s\n: osc amp=~r\n",
        "bpm=120 step=1b sr=8000\n~r: ramp dur=1s sync=loose\n: osc amp=~r\n",
        "bpm=120 step=1b sr=8000\n~r: ramp dur=1s dur=2s\n: osc amp=~r\n",
        "bpm=120 step=1b sr=8000\n~r: ramp dur=1s wibble=1\n: osc amp=~r\n",
    ] {
        assert!(render(source).is_err(), "{source}");
    }
    let err = render("bpm=120 step=1b sr=8000\n~r: ramp dur=1s\n: osc pitch=~r<C4\n").unwrap_err();
    assert!(err.message.contains("not a slide"), "{}", err.message);
}

// --- Reverb topology and level ---

#[test]
fn reverb_type_and_level_render() {
    for topology in ["fdn", "dattorro"] {
        let source = format!(
            "bpm=120 step=1b sr=8000 ch=2\nfx:\nosc pitch=$pitch amp=$amp\nreverb type={topology} decay=1s size=1 predelay=10ms damp=0.5 mod=0.2 width=1 mix=0.5 level=0.5\n\n: fx pitch=C4 amp=0.3\n"
        );
        let render = render_ok(&source);
        assert!(!render.samples.is_empty(), "{topology}");
    }
    assert!(render("bpm=120 step=1b sr=8000\nblk:\nosc\nreverb type=plate\n\n: blk\n").is_err());
}

// --- Chord slide targets ---

#[test]
fn literal_and_slot_chord_slide_targets_match() {
    let literal = render_ok(
        "bpm=120 step=1b sr=8000\n~s: slide dur=0.2s:lin\n&t: 01\n: osc pitch=~s<C3,E3,G3 tie=&t amp=0.3\n",
    );
    let slot = render_ok(
        "bpm=120 step=1b sr=8000\n~s: slide dur=0.2s:lin\n&c: [C3,E3,G3 -]\n&t: 01\n: osc pitch=~s<&c tie=&t amp=0.3\n",
    );
    assert_eq!(literal.samples, slot.samples);
}

#[test]
fn chord_slide_glides_every_voice() {
    // Arriving on the second chord glides all three voices, so the render
    // differs from the same tied chords without a slide.
    let glided = render_ok(
        "bpm=120 step=1b sr=8000\n~s: slide dur=0.2s:lin\n&p: [C3,E3,G3 C4,E4,G4]\n&t: 01\n: osc pitch=~s<&p tie=&t amp=0.3\n",
    );
    let stepped = render_ok(
        "bpm=120 step=1b sr=8000\n&p: [C3,E3,G3 C4,E4,G4]\n&t: 01\n: osc pitch=&p tie=&t amp=0.3\n",
    );
    assert_eq!(glided.samples.len(), stepped.samples.len());
    assert_ne!(glided.samples, stepped.samples);
}

#[test]
fn chord_slide_source_conflicts_are_reported() {
    // A literal chord target plus a chord slot is two polyphonic sources.
    assert!(render(
        "bpm=120 step=1b sr=8000\n~s: slide dur=0.2s:lin\n&c: [C3,E3,G3]\n: osc pitch=~s<C3,E3,G3+&c\n"
    )
    .is_err());
    // Two distinct chord slots are also rejected.
    assert!(render(
        "bpm=120 step=1b sr=8000\n~s: slide dur=0.2s:lin\n&c1: [C3,E3]\n&c2: [G3,B3]\n: osc pitch=~s<&c1+&c2\n"
    )
    .is_err());
}

// --- Envelopes ---

#[test]
fn envelope_release_extends_the_pattern_buffer() {
    let render = render_ok(
        "bpm=120 step=1b sr=8\n~env: adsr attack=0s:lin decay=0s:lin sustain=1 release=0.5s:lin\n: osc pitch=C4 dur=0.25s amp=~env\n",
    );
    // Logical end 0.5 s (4 samples); release tail to 0.75 s (6 samples).
    assert_eq!(render.samples.len(), 6);
}

/// A one-command score whose `env` declaration uses `params`.
fn env_score(constructor: &str, params: &str) -> String {
    format!("bpm=120 step=1b sr=8\n~env: {constructor} {params}\n: osc pitch=C4 amp=~env\n")
}

#[test]
fn env_accepts_all_fourteen_valid_combinations() {
    let valid = [
        // One-shot.
        "decay=0.1s",
        "attack=0.1s decay=0.1s",
        "hold=0.1s decay=0.1s",
        "attack=0.1s hold=0.1s decay=0.1s",
        // Gated decay+sustain.
        "decay=0.1s sustain=0.5",
        "attack=0.1s decay=0.1s sustain=0.5",
        "hold=0.1s decay=0.1s sustain=0.5",
        "attack=0.1s hold=0.1s decay=0.1s sustain=0.5",
        "decay=0.1s sustain=0.5 release=0.1s",
        "attack=0.1s decay=0.1s sustain=0.5 release=0.1s",
        "hold=0.1s decay=0.1s sustain=0.5 release=0.1s",
        "attack=0.1s hold=0.1s decay=0.1s sustain=0.5 release=0.1s",
        // Gated attack-release.
        "release=0.1s",
        "attack=0.1s release=0.1s",
    ];
    assert_eq!(valid.len(), 14);
    for params in valid {
        assert!(render(&env_score("env", params)).is_ok(), "env {params}");
    }
    // The `adsr` alias accepts the same declarations, including `ADS` and
    // a full `AHDSR`.
    assert!(render(&env_score("adsr", "decay=0.1s")).is_ok());
    assert!(render(&env_score(
        "adsr",
        "attack=0.1s hold=0.05s decay=0.1s sustain=0.5 release=0.2s"
    ))
    .is_ok());
}

#[test]
fn env_rejects_all_eighteen_invalid_combinations() {
    let invalid = [
        ("", "env requires at least one parameter"),
        ("hold=0.1s", "env parameter 'hold' requires 'decay'"),
        (
            "attack=0.1s hold=0.1s",
            "env parameter 'hold' requires 'decay'",
        ),
        (
            "hold=0.1s release=0.1s",
            "env parameter 'hold' requires 'decay'",
        ),
        (
            "attack=0.1s hold=0.1s release=0.1s",
            "env parameter 'hold' requires 'decay'",
        ),
        (
            "hold=0.1s sustain=0.5",
            "env parameter 'hold' requires 'decay'",
        ),
        (
            "attack=0.1s hold=0.1s sustain=0.5",
            "env parameter 'hold' requires 'decay'",
        ),
        (
            "hold=0.1s sustain=0.5 release=0.1s",
            "env parameter 'hold' requires 'decay'",
        ),
        (
            "attack=0.1s hold=0.1s sustain=0.5 release=0.1s",
            "env parameter 'hold' requires 'decay'",
        ),
        ("sustain=0.5", "env parameter 'sustain' requires 'decay'"),
        (
            "attack=0.1s sustain=0.5",
            "env parameter 'sustain' requires 'decay'",
        ),
        (
            "sustain=0.5 release=0.1s",
            "env parameter 'sustain' requires 'decay'",
        ),
        (
            "attack=0.1s sustain=0.5 release=0.1s",
            "env parameter 'sustain' requires 'decay'",
        ),
        (
            "decay=0.1s release=0.1s",
            "env with 'decay' and 'release' requires 'sustain'",
        ),
        (
            "attack=0.1s decay=0.1s release=0.1s",
            "env with 'decay' and 'release' requires 'sustain'",
        ),
        (
            "hold=0.1s decay=0.1s release=0.1s",
            "env with 'decay' and 'release' requires 'sustain'",
        ),
        (
            "attack=0.1s hold=0.1s decay=0.1s release=0.1s",
            "env with 'decay' and 'release' requires 'sustain'",
        ),
        (
            "attack=0.1s",
            "env with 'attack' requires 'decay' or 'release'",
        ),
    ];
    assert_eq!(invalid.len(), 18);
    for (params, expected) in invalid {
        let err = render(&env_score("env", params)).unwrap_err();
        assert_eq!(err.line, Some(2), "{params}");
        assert_eq!(err.message, expected, "{params}");
    }
}

#[test]
fn env_parameter_errors_are_reported_at_the_declaration() {
    // `hold` rejects any curve modifier.
    for params in ["hold=0.1s:lin decay=0.1s", "hold=0.1s:exp decay=0.1s"] {
        let err = render(&env_score("env", params)).unwrap_err();
        assert_eq!(err.line, Some(2), "{params}");
        assert!(
            err.message.contains("does not accept a curve modifier"),
            "{params}: {}",
            err.message
        );
    }
    for (params, expected) in [
        (
            "attack=0.1s attack=0.2s decay=0.1s",
            "duplicate env parameter 'attack'",
        ),
        (
            "decay=0.1s sustain=0.5 sustain=0.4",
            "duplicate env parameter 'sustain'",
        ),
        ("nope=1", "unknown env parameter 'nope'"),
    ] {
        let err = render(&env_score("env", params)).unwrap_err();
        assert_eq!(err.line, Some(2), "{params}");
        assert_eq!(err.message, expected, "{params}");
    }
    // A token without `=` is malformed.
    let err = render(&env_score("env", "decay")).unwrap_err();
    assert_eq!(err.line, Some(2));
    assert!(
        err.message.contains("expected NAME=VALUE"),
        "{}",
        err.message
    );
}

#[test]
fn env_durations_and_sustain_are_checked() {
    // Negative, unitless, rest, slot, and division-by-zero values fail.
    for params in [
        "decay=-0.1s",
        "decay=1",
        "decay=.",
        "decay=&0",
        "hold=&0 decay=0.1s",
        "sustain=1/0",
    ] {
        assert!(render(&env_score("env", params)).is_err(), "{params}");
    }
}

#[test]
fn env_declarations_expand_variables() {
    let per_param = render_ok(
        "bpm=120 step=1b sr=8\n~env: env decay=$d sustain=$s release=$r\n: d=0.1s s=0.5 r=0.2s | osc pitch=C4 amp=~env\n",
    );
    let whole = render_ok(
        "bpm=120 step=1b sr=8\n~env: env $d sustain=0.5 release=0.2s\n: d=decay=0.1s | osc pitch=C4 amp=~env\n",
    );
    let literal = render_ok(
        "bpm=120 step=1b sr=8\n~env: env decay=0.1s sustain=0.5 release=0.2s\n: osc pitch=C4 amp=~env\n",
    );
    assert_eq!(per_param.samples, literal.samples);
    assert_eq!(whole.samples, literal.samples);
}

#[test]
fn env_signal_misuse_is_reported() {
    // Slide syntax on an env is an envelope/slide mix-up.
    for target in ["~e<C4", "~e>C4"] {
        let err = render(&format!(
            "bpm=120 step=1b sr=8\n~e: env decay=0.1s\n: osc pitch={target} amp=0.5\n"
        ))
        .unwrap_err();
        assert!(
            err.message.contains("envelope, not a slide"),
            "{target}: {}",
            err.message
        );
    }
    // Post-bus use in an instrument block is forbidden.
    assert!(render(
        "bpm=120 step=1b sr=8000\n~e: env decay=0.1s\nblk:\nosc\nbus\ngain level=~e\n\n: blk pitch=C4 amp=0.5\n"
    )
    .is_err());
}

#[test]
fn envelope_curves_and_scaling() {
    let render = render_ok(
        "bpm=120 step=1b sr=8\n~env: adsr attack=0.5s:exp decay=0s:lin sustain=1 release=0.5s:exp\n: osc pitch=C4 amp=~env*0.5\n",
    );
    assert_eq!(render.samples.len(), 8);
}

#[test]
fn envelope_scalar_amplitude_is_multiplicative() {
    let full = render_ok(
        "bpm=120 step=1b sr=8\n~env: adsr attack=0s:lin decay=0s:lin sustain=1 release=0s:lin\n: osc pitch=C4 amp=~env\n",
    );
    let scaled = render_ok(
        "bpm=120 step=1b sr=8\n~env: adsr attack=0s:lin decay=0s:lin sustain=1 release=0s:lin\n: osc pitch=C4 amp=~env*0.5\n",
    );
    for (a, b) in full.samples.iter().zip(scaled.samples.iter()) {
        assert!((a * 0.5 - b).abs() < 1e-9);
    }
}

#[test]
fn independent_voices_do_not_share_envelope_state() {
    // The second voice starts its own attack; it is not continuing the
    // first voice's envelope.
    let render = render_ok(
        "bpm=120 step=1b sr=8\n~env: adsr attack=0.5s:lin decay=0s:lin sustain=1 release=0s:lin\n&0: 01\n: osc pitch=C4+&0 amp=~env\n",
    );
    assert_eq!(render.samples.len(), 8);
}

// --- Slides ---

#[test]
fn first_note_resolves_a_slide_target_directly() {
    let render =
        render_ok("bpm=120 step=1b sr=8\n~s: slide dur=0.25s:lin\n: osc pitch=~s<C4 amp=0.5\n");
    let plain = render_ok("bpm=120 step=1b sr=8\n: osc pitch=C4 amp=0.5\n");
    assert_eq!(render.samples, plain.samples);
}

#[test]
fn arriving_slide_reaches_the_target_at_its_onset() {
    let slid = render_ok(
        "bpm=120 step=1b sr=8\n~s: slide dur=0.25s:lin\n&0: 05\n&t: 01\n: osc pitch=~s<C4+&0 tie=&t amp=0.5\n",
    );
    assert_eq!(slid.samples.len(), 8);
}

#[test]
fn arriving_slide_must_fit_before_its_onset() {
    // A 1 s slide cannot fit in a 0.5 s step.
    let err = render(
        "bpm=120 step=1b sr=8\n~s: slide dur=1s:lin\n&0: 05\n&t: 01\n: osc pitch=~s<C4+&0 tie=&t amp=0.5\n",
    )
    .unwrap_err();
    assert!(err.message.contains("arriving"), "{}", err.message);
}

#[test]
fn departing_slide_starts_at_its_onset() {
    let slid = render_ok(
        "bpm=120 step=1b sr=8\n~s: slide dur=0.25s:lin\n&0: 05\n&t: 01\n: osc pitch=~s>C4+&0 tie=&t amp=0.5\n",
    );
    assert_eq!(slid.samples.len(), 8);
}

#[test]
fn departing_slide_cannot_cross_the_next_onset() {
    let err = render(
        "bpm=120 step=1b sr=8\n~s: slide dur=1s:lin\n&0: 050\n&t: 011\n: osc pitch=~s>C4+&0 tie=&t amp=0.5\n",
    )
    .unwrap_err();
    assert!(err.message.contains("departing"), "{}", err.message);
}

#[test]
fn compound_slide_targets_are_accepted() {
    assert!(render(
        "bpm=120 step=1b sr=8\n~s: slide dur=0.25s:lin\n&0: 05\n&t: 01\n&g: 11\n: osc pitch=~s<(&g+&0) tie=&t amp=0.5\n"
    )
    .is_ok());
}

#[test]
fn slide_signals_work_for_amp() {
    assert!(render(
        "bpm=120 step=1b sr=8\n~s: slide dur=0.25s:lin\n&0: z0\n&t: 01\n: osc amp=~s>0.5 tie=&t\n"
    )
    .is_ok());
}

// --- Signal namespace ---

#[test]
fn signals_slots_and_variables_share_spellings() {
    let render = render_ok(
        "bpm=120 step=1b sr=8\n&env: 0123\n~env2: adsr attack=0s:lin decay=0s:lin sustain=1 release=0s:lin\nx=2\n: osc pitch=C4+&env transpose=$x amp=~env2\n",
    );
    assert_eq!(render.samples.len(), 16);
}

#[test]
fn undefined_signals_are_reported() {
    let err = render("bpm=120 step=1b sr=8\n: osc amp=~missing\n").unwrap_err();
    assert!(err.message.contains("undefined signal"), "{}", err.message);
}

#[test]
fn envelope_and_slide_constructors_are_not_interchangeable() {
    assert!(render(
        "bpm=120 step=1b sr=8\n~env: adsr attack=0s:lin decay=0s:lin sustain=1 release=0s:lin\n: osc pitch=~env<C4 amp=0.5\n"
    )
    .is_err());
    assert!(render("bpm=120 step=1b sr=8\n~s: slide dur=0.1s:lin\n: osc amp=~s\n").is_err());
}

#[test]
fn signal_declarations_are_dynamically_scoped() {
    // The envelope attack references a command-local variable.
    let render = render_ok(
        "bpm=120 step=1b sr=8\n~env: adsr attack=$a decay=0s:lin sustain=1 release=0s:lin\n: a=0.25s | osc pitch=C4 amp=~env\n",
    );
    assert_eq!(render.samples.len(), 4);
}

// --- Pattern fill and tails ---

#[test]
fn pattern_duration_is_the_maximum_command_duration() {
    let render = render_ok(
        "bpm=120 step=1b sr=8\n&0: 0123\n&1: 01\n: osc pitch=C4+&0 amp=0.2\n: osc pitch=C4+&1 amp=0.2\n\n: osc pitch=C4 amp=0.1\n",
    );
    assert_eq!(render.samples.len(), 20);
}

#[test]
fn fill_stops_at_the_logical_end_not_the_tail() {
    // A one-step line fills to the four-step pattern end; its envelope tail
    // must not cause extra fill notes.
    let render = render_ok(
        "bpm=120 step=1b sr=8\n~env: adsr attack=0s:lin decay=0s:lin sustain=0.5 release=0.25s:lin\n&0: 0123\n: osc pitch=C4+&0 amp=0.1\n: osc pitch=C3 amp=~env\n",
    );
    // Logical end 2 s (16 samples); tail to 2.25 s (18 samples).
    assert_eq!(render.samples.len(), 18);
}

#[test]
fn pattern_tails_overlap_the_next_pattern_without_moving_it() {
    let render = render_ok(
        "bpm=120 step=1b sr=8\n: osc pitch=C4 dur=1.5s amp=0.25\n\n: osc pitch=C4 amp=0.25\n",
    );
    // First pattern logical end 0.5 s, tail to 1.5 s; second starts at 0.5 s.
    assert_eq!(render.samples.len(), 12);
    assert!(render.samples[4..8].iter().any(|&s| s != 0.0));
}

#[test]
fn shorter_command_cycles_to_fill_the_pattern() {
    let cycled = render_ok(
        "bpm=120 step=1b sr=8\n&0: 0123\n: osc pitch=C4+&0 amp=0.25\n: osc pitch=G3 amp=0.25\n",
    );
    let explicit = render_ok(
        "bpm=120 step=1b sr=8\n&0: 0123\n&1: 0000\n: osc pitch=C4+&0 amp=0.25\n: osc pitch=G3+&1 amp=0.25\n",
    );
    assert_eq!(cycled.samples.len(), 16);
    // The cycled line repeats its one note; the phase resets each note, so
    // it is not identical to a single four-note line, but the buffer length
    // and pitch set match.
    assert_eq!(cycled.samples.len(), explicit.samples.len());
}

#[test]
fn fill_ignores_floating_point_rounding_drift() {
    // At 72 BPM, summing 16 x 1b drifts ~1.8e-15 s above 1 x 16b and ~5.3e-15 s
    // above 32 x 1/2b. Neither shorter-by-epsilon line should trigger an extra
    // phantom fill note extending past the 16-beat (40/3 s) pattern.
    let render = render_ok(
        "bpm=72 step=1b sr=120 ch=1\n\
         &s16: 0000000000000000\n\
         &s32: 00000000000000000000000000000000\n\
         : osc pitch=C4+&s16 amp=0.1\n\
         : osc pitch=C4+&s32 step=1/2b dur=1/2b amp=0.1\n\
         : osc pitch=C4 step=16b dur=16b amp=0.1\n",
    );
    // 16 beats at 72 BPM = 40/3 s; at sr=120 that is exactly 1600 samples.
    assert_eq!(render.samples.len(), 1600);
}

// --- Variables, scopes, and selections (regression) ---

#[test]
fn global_variables_are_dynamically_evaluated_at_use() {
    let dynamic = render_ok("x=1 y=$x x=2\n: osc pitch=C4 transpose=$y amp=0.5\n");
    let expected = render_ok(": osc pitch=C4 transpose=2 amp=0.5\n");
    assert_eq!(dynamic.samples, expected.samples);
}

#[test]
fn variables_and_slots_share_spellings_but_not_namespaces() {
    let render =
        render_ok("bpm=120 step=1b sr=8\nx=7\n&x: 0123\n: osc pitch=C4+&x transpose=$x amp=0.5\n");
    assert_eq!(render.samples.len(), 16);
}

#[test]
fn command_local_overrides_shadow_globals() {
    let shadowed = render_ok("amp=0.8\n: amp=$amp/2 | osc pitch=C4 | gain\n");
    let osc_read = render_ok("amp=0.8\n: osc pitch=C4 amp=$amp/2\n");
    let expected = render_ok(": osc pitch=C4 amp=0.4\n");
    assert_eq!(shadowed.samples, expected.samples);
    assert_eq!(osc_read.samples, expected.samples);
}

#[test]
fn undefined_and_circular_variables_are_reported_with_a_backtrace() {
    let err = render("a=$b\nb=$c\n: osc transpose=$a\n").unwrap_err();
    assert!(err.message.contains("undefined variable '$c'"));
    assert!(err.message.contains("$a"));
    let err = render("a=$b\nb=$a\n: osc transpose=$a\n").unwrap_err();
    assert!(err.message.contains("circular"));
}

#[test]
fn dotted_variable_and_slot_names_work() {
    let dotted = render_ok(
        "bpm=120 step=1b sr=8\no2.wave=3\n&mel.ody: 0123\n: osc pitch=C4+&mel.ody transpose=$o2.wave amp=0.5\n",
    );
    let flat = render_ok(
        "bpm=120 step=1b sr=8\no2wave=3\n&melody: 0123\n: osc pitch=C4+&melody transpose=$o2wave amp=0.5\n",
    );
    assert_eq!(dotted.samples, flat.samples);
}

#[test]
fn subtraction_does_not_swallow_a_preceding_identifier() {
    // `$x-12` is `($x) - 12`, not an undefined dotted name `x-12`.
    let subtract = render_ok("x=60\n: osc pitch=C4 transpose=$x-12 amp=0.5\n");
    let literal = render_ok(": osc pitch=C4 transpose=48 amp=0.5\n");
    assert_eq!(subtract.samples, literal.samples);
}

#[test]
fn braced_expansion_matches_plain_expansion() {
    let braced = render_ok("x=5\n: osc pitch=C4 transpose=${x} amp=0.5\n");
    let plain = render_ok("x=5\n: osc pitch=C4 transpose=$x amp=0.5\n");
    assert_eq!(braced.samples, plain.samples);
}

#[test]
fn braced_defaults_apply_only_when_unbound_and_stay_lazy() {
    // Unbound: the default is used.
    let defaulted = render_ok(": osc pitch=C4 transpose=${missing=3} amp=0.5\n");
    let literal = render_ok(": osc pitch=C4 transpose=3 amp=0.5\n");
    assert_eq!(defaulted.samples, literal.samples);
    // Bound: the default is not evaluated, so an undefined reference in it
    // is harmless.
    let bound = render_ok("x=5\n: osc pitch=C4 transpose=${x=$undefined} amp=0.5\n");
    let literal5 = render_ok(": osc pitch=C4 transpose=5 amp=0.5\n");
    assert_eq!(bound.samples, literal5.samples);
}

#[test]
fn braced_defaults_nest() {
    let nested = render_ok(": osc pitch=C4 transpose=${a=${b=7}} amp=0.5\n");
    let literal = render_ok(": osc pitch=C4 transpose=7 amp=0.5\n");
    assert_eq!(nested.samples, literal.samples);
}

#[test]
fn malformed_braced_expansions_are_reported() {
    for source in [
        ": osc pitch=C4 transpose=${} amp=0.5\n",
        ": osc pitch=C4 transpose=${=1} amp=0.5\n",
        ": osc pitch=C4 transpose=${a=} amp=0.5\n",
        ": osc pitch=C4 transpose=${a amp=0.5\n",
    ] {
        assert!(render(source).is_err(), "source {source:?}");
    }
}

#[test]
fn lfo_signals_render_and_validate_arguments() {
    let sine = render_ok(
        "bpm=120 sr=8000\n~lfo1: lfo shape=sine rate=2hz\n: osc pitch=C4 amp=0.5 transpose=~lfo1\n",
    );
    assert!(sine.samples.iter().all(|s| s.is_finite() && s.abs() <= 1.0));
    // `period` in beats and milliseconds both work.
    assert!(render("~l: lfo shape=tri period=1/2b\n: osc amp=0.5 transpose=~l\n").is_ok());
    assert!(render("~l: lfo shape=saw period=10ms\n: osc amp=0.5 transpose=~l\n").is_ok());
    // Exactly one of rate/period.
    assert!(render("~l: lfo shape=sine rate=2 period=1b\n: osc transpose=~l\n").is_err());
    assert!(render("~l: lfo shape=sine\n: osc transpose=~l\n").is_err());
    // Unknown/duplicate parameters, unknown shape, non-positive rate.
    assert!(render("~l: lfo shape=wibble rate=1\n: osc transpose=~l\n").is_err());
    assert!(render("~l: lfo shape=sine rate=1 nope=2\n: osc transpose=~l\n").is_err());
    assert!(render("~l: lfo shape=sine rate=1 rate=2\n: osc transpose=~l\n").is_err());
    assert!(render("~l: lfo shape=sine rate=0\n: osc transpose=~l\n").is_err());
    // Slots and signals are rejected inside lfo arguments.
    assert!(render("&r: 1\n~l: lfo shape=sine rate=&r\n: osc transpose=~l\n").is_err());
    assert!(render("~l: lfo shape=sine rate=~other\n: osc transpose=~l\n").is_err());
    // Slide syntax on an lfo is a compile error.
    assert!(render("~l: lfo shape=sine rate=1\n: osc transpose=~l<C4\n").is_err());
}

#[test]
fn an_lfo_in_amp_does_not_extend_voice_lifetime() {
    // The command duration is a single step, so the rendered buffer is
    // exactly one step long even though the amp is an infinite LFO.
    let render =
        render_ok("bpm=120 step=1b sr=8000\n~l: lfo shape=sine rate=1\n: osc pitch=C4 amp=~l\n");
    assert_eq!(render.samples.len(), 4000);
}

#[test]
fn free_lfo_is_continuous_across_patterns_and_resets_at_selection() {
    // Two sequential selected patterns with a free LFO: the second pattern's
    // first sample continues the LFO phase from the first pattern's length.
    let continuous = render_ok(
        "bpm=120 step=1b sr=8\n~l: lfo shape=saw rate=1 sync=free\n: osc pitch=C4 amp=0.5 transpose=~l\n\n: osc pitch=C4 amp=0.5 transpose=~l\n",
    );
    // A key-synced LFO restarts in the second pattern, so the two differ.
    let keyed = render_ok(
        "bpm=120 step=1b sr=8\n~l: lfo shape=saw rate=1 sync=key\n: osc pitch=C4 amp=0.5 transpose=~l\n\n: osc pitch=C4 amp=0.5 transpose=~l\n",
    );
    assert_ne!(continuous.samples, keyed.samples);
}

#[test]
fn voice_blocks_match_inline_osc() {
    // A one-oscillator block that applies `$amp` is sample-identical to
    // `: osc`.
    let block = render_ok(
        "bpm=120 step=1b sr=8000\nblk:\nosc wave=sine pitch=$pitch\ngain level=$amp\n\n: blk pitch=C4 amp=0.5\n",
    );
    let inline = render_ok("bpm=120 step=1b sr=8000\n: osc pitch=C4 amp=0.5\n");
    assert_eq!(block.samples, inline.samples);
}

#[test]
fn block_stack_and_scope_errors_are_reported() {
    // `dup` on an empty stack underflows during lazy compilation.
    let err = render("blk:\ndup\n\n: blk\n").unwrap_err();
    assert!(err.message.contains("underflow"), "{}", err.message);
    // Two signals left on the stack at the end is not a voice block.
    let err = render("blk:\nosc\nosc\n\n: blk\n").unwrap_err();
    assert!(err.message.contains("one signal"), "{}", err.message);
    // Direct recursion is rejected with a call chain.
    let err = render("a:\nb\n\nb:\na\n\n: a\n").unwrap_err();
    assert!(err.message.contains("recursive"), "{}", err.message);
    // An unknown word inside a block is reported at invocation.
    let err = render("blk:\nwibble\n\n: blk\n").unwrap_err();
    assert!(err.message.contains("unknown block word"));
}

#[test]
fn post_bus_rejects_slots_and_voice_bindings() {
    assert!(render("blk:\nosc\nbus\ngain level=$pitch\n\n: blk\n").is_err());
    assert!(render("&x: 1\nblk:\nosc\nbus\ngain level=&x\n\n: blk\n").is_err());
    // An LFO is allowed after bus.
    assert!(render(
        "~l: lfo shape=sine rate=1\nblk:\nosc\nbus\npan pos=~l\n\n: blk pitch=C4 amp=0.3\n"
    )
    .is_ok());
}

#[test]
fn bus_unison_makes_true_stereo_and_stays_bounded() {
    let unity = render(
        "bpm=120 step=1b sr=8000 ch=2\nblk:\nosc wave=saw pitch=$pitch\ngain level=$amp\nbus unison=1 spread=0\n\n: blk pitch=C4 amp=0.5\n",
    )
    .unwrap();
    // `unison=1, spread=0` is exact unity and identical channels.
    for frame in unity.samples.chunks(2) {
        assert_eq!(frame[0], frame[1]);
    }

    let wide = render(
        "bpm=120 step=1b sr=8000 ch=2\nblk:\nosc wave=saw pitch=$pitch\ngain level=$amp\nbus unison=2 detune=0.5 spread=1\n\n: blk pitch=C4 amp=0.5\n",
    )
    .unwrap();
    assert!(wide.samples.chunks(2).any(|frame| frame[0] != frame[1]));
    assert!(wide
        .samples
        .iter()
        .all(|s| s.is_finite() && (-1.0..=1.0).contains(s)));
}

#[test]
fn block_filters_and_effects_render_finite_stereo() {
    let render = render(
        "bpm=120 step=1b sr=8000 ch=2\nblk:\nosc wave=sine pitch=$pitch\ndup\nosc wave=saw pitch=$pitch fm=1.5\nmix balance=0.4\nfilter type=lp24 freq=900 q=3 drive=0.2 track=0.5\ngain level=$amp\nbus\ndistort type=soft drive=0.4 cutoff=5000 level=0.7\neq freq=800 gain=-3db tone=0.2\npan pos=-0.5\ndelay type=cross time=1/8b feedback=0.2 mix=0.3\nchorus voices=2 delay=10ms depth=0.3 rate=0.5 level=0.2\n\n: blk pitch=C4 amp=0.2\n",
    )
    .unwrap();
    assert!(render
        .samples
        .iter()
        .all(|s| s.is_finite() && s.abs() <= 1.0));
    assert!(render.samples.iter().any(|s| *s != 0.0));
}

#[test]
fn block_calls_block_with_local_arguments() {
    // The helper block is inlined against the caller's stack and scope.
    let nested = render_ok(
        "bpm=120 step=1b sr=8000\nhelper:\ngain level=$v\n\nblk:\nosc wave=sine pitch=$pitch\nhelper v=$amp\n\n: blk pitch=C4 amp=0.5\n",
    );
    let flat = render_ok(
        "bpm=120 step=1b sr=8000\nblk:\nosc wave=sine pitch=$pitch\ngain level=$amp\n\n: blk pitch=C4 amp=0.5\n",
    );
    assert_eq!(nested.samples, flat.samples);
}

#[test]
fn short_plucks_into_long_delays_ring_out_and_terminate() {
    let render = render(
        "bpm=120 step=1b sr=8000 ch=1\nblk:\nosc wave=sine pitch=$pitch\ngain level=$amp\nbus tail=2s\ndelay type=stereo time=500ms feedback=0.5 mix=1.0\n\n: blk pitch=C4 dur=50ms amp=0.5\n",
    )
    .unwrap();
    // The 50 ms pluck ends at sample 400; the 500 ms delay echo appears at
    // sample 4400 and must not be cut off by the silence detector.
    assert!(render.samples.len() > 4400, "len {}", render.samples.len());
    assert!(
        render.samples[4390..4500].iter().any(|s| s.abs() > 1e-3),
        "the delayed echo was cut off"
    );
    // The buffer is trimmed after the echoes die out, well before the 2 s
    // tail ceiling.
    assert!(render.samples.len() < 20_000);
}

#[test]
fn a_bus_tail_rings_into_a_following_pattern() {
    let render = render(
        "bpm=120 step=1b sr=8000 ch=1\nblk:\nosc wave=sine pitch=$pitch\ngain level=$amp\nbus tail=1s\ndelay type=stereo time=250ms feedback=0.6 mix=1.0\n\n: blk pitch=C4 dur=50ms amp=0.5\n\n: osc pitch=G4 amp=0.5\n",
    )
    .unwrap();
    // The second 0.5 s pattern starts at sample 4000; the first pattern's
    // delayed echo (250 ms, then repeats) overlaps into it.
    assert!(render.samples.len() > 4000);
}

#[test]
fn unknown_command_names_are_reported_at_the_command() {
    // The parser accepts any identifier; the evaluator reports an unknown
    // one. A block defined inside an open pattern is also rejected.
    let err = render(": oscx\n").unwrap_err();
    assert!(
        err.message.contains("unknown command 'oscx'"),
        "{}",
        err.message
    );
    let err = render(": osc\nfoo:\nosc\n").unwrap_err();
    assert!(err.message.contains("before a pattern"), "{}", err.message);
}

#[test]
fn sine_is_no_longer_a_builtin_command() {
    // `sine` is an ordinary identifier now: `: sine` is an unknown command
    // unless the user defines a `sine:` block.
    let err = render("bpm=120 step=1b sr=8\n: sine pitch=C4\n").unwrap_err();
    assert!(
        err.message.contains("unknown command 'sine'"),
        "{}",
        err.message
    );
    let block = render_ok(
        "bpm=120 step=1b sr=8\nsine:\nosc pitch=$pitch amp=$amp\n\n: sine pitch=C4 amp=0.5\n",
    );
    let osc = render_ok("bpm=120 step=1b sr=8\n: osc pitch=C4 amp=0.5\n");
    assert_eq!(block.samples, osc.samples);
}

#[test]
fn a_pre_bus_gain_envelope_extends_the_voice() {
    // One 0.5 s step (4000 samples); the 0.5 s release on the pre-bus gain
    // extends the voice to 1 s.
    let render = render_ok(
        "bpm=120 step=1b sr=8000\n~e: adsr attack=0s:lin decay=0s:lin sustain=1 release=0.5s:lin\nblk:\nosc wave=sine pitch=$pitch\ngain level=$amp*~e\n\n: blk pitch=C4 amp=0.5\n",
    );
    assert_eq!(render.samples.len(), 8000);
}

#[test]
fn dsp_scalar_errors_are_eager() {
    // A scalar division by zero in a pre-bus DSP parameter fails at
    // compile time, even though the command is otherwise one silent step.
    let err = render("blk:\nosc\nfilter freq=1/0\n\n: blk\n").unwrap_err();
    assert!(err.message.contains("division by zero"), "{}", err.message);
    let err = render("blk:\nosc pw=1/&z\n\n&z: 0\n: blk\n").unwrap_err();
    assert!(err.message.contains("division by zero"), "{}", err.message);
}

#[test]
fn block_braced_defaults_and_mono_stereo_downmix() {
    let source = "\
sr=8000 ch=2 bpm=120 step=0.25b
blk:
osc wave=${wave=saw} pitch=$pitch+${semi=0} detune=${detune=0}
filter type=${ftype=lp24} freq=${cutoff=1200} q=${q=1.2} drive=${drive=0.1}
gain level=$amp
bus unison=${unison=1} detune=${u.detune=0} spread=${u.spread=0} phase=${u.phase=0} transpose=${u.transpose=0} tail=${tail=0.1s}
pan pos=${pan=0}

&0: 047
: blk degree=&0 root=D4 amp=0.2 unison=3 u.detune=0.15 u.spread=0.9 u.phase=0.4 u.transpose=0.05 pan=-0.2
";
    let stereo = render(source).unwrap();
    assert_eq!(stereo.channels, 2);
    assert!(stereo
        .samples
        .iter()
        .all(|s| s.is_finite() && (-1.0..=1.0).contains(s)));
    assert!(stereo.samples.chunks(2).any(|f| f[0] != f[1]));

    let mono = render(&source.replace("ch=2", "ch=1")).unwrap();
    assert_eq!(mono.channels, 1);
    assert_eq!(mono.samples.len(), stereo.samples.len() / 2);
    for (m, s) in mono.samples.iter().zip(stereo.samples.chunks(2)) {
        assert!((m - 0.5 * (s[0] + s[1])).abs() < 1e-12);
    }
}

#[test]
fn block_stack_routing_dual_osc_sub_and_ring_mod() {
    // Exercises `dup`, `swap`, `over`, `rot`, `mul`, `mix`, `add`, `sub`,
    // and `drop` in a dual-oscillator + sub + ring-modulation graph.
    let source = "\
sr=8000 ch=2 bpm=120 step=0.25b
~mod: env attack=4ms decay=80ms:exp
synth:
osc wave=saw pitch=$pitch+7 pw=0.5 sync=1 sync.pitch=$pitch
dup
dup
osc wave=pulse pitch=$pitch pw=0.5-~mod*0.25 detune=0.06 fm=~mod*0.5
swap
osc wave=pulse pitch=$pitch-12 pw=0.5 detune=0.04 fm=0
mix balance=0.35
over
over
mul
rot
swap
mix balance=0.25
mix balance=0.5
dup
dup
add
swap
sub
dup
drop
gain level=$amp
bus tail=0s

: synth pitch=D4 amp=0.2
";
    let out = render(source).unwrap();
    assert!(out
        .samples
        .iter()
        .all(|s| s.is_finite() && (-1.0..=1.0).contains(s)));
    assert!(out.samples.iter().any(|&s| s != 0.0));
}

#[test]
fn block_osc_noise_sync_and_post_bus_fx_building_blocks() {
    // Exercises hard-synced noise, bp12/hp12 filters, distort (asym/hard),
    // crush, phaser, pingpong delay with fractional beat time and spread,
    // and LFO-modulated pan across concurrent commands and sequential patterns.
    let source = "\
sr=12000 ch=2 bpm=120 step=0.25b scale=minor root=D4
~p.env: env attack=2ms decay=60ms:exp
~pad.amp: adsr attack=20ms decay=40ms:exp sustain=0.6 release=40ms:exp
~pad.flt: adsr attack=10ms decay=50ms:exp sustain=0.3 release=30ms:exp
~sweep: lfo shape=sine period=2b sync=free
~vib: lfo shape=tri rate=5hz sync=key
~panlfo: lfo shape=sine period=1b sync=free

perc:
osc wave=tri pitch=$pitch+~p.env*7
osc wave=noise sync=1 sync.pitch=$pitch seed=47
mix balance=0.45
filter type=bp12 freq=1100+~p.env*1200 q=2 track=0.5
gain level=$amp*~p.env
bus tail=0.2s
distort type=asym drive=0.25 cutoff=3000 level=0.5
pan pos=~panlfo*0.8
delay type=pingpong time=3/8b spread=5ms feedback=0.25 tone=-0.2 mix=0.25

fx:
osc wave=noise seed=73
filter type=hp12 freq=1200+~sweep*400 q=1.5
gain level=$amp*~pad.amp
bus tail=0.2s
distort type=hard drive=0.2 cutoff=5000 level=0.4
crush rate=4000 bits=6 mix=0.5
phaser stages=4 depth=0.7 rate=0.6 feedback=0.35 mix=0.45
eq freq=900 gain=2db q=1 tone=0.15
chorus voices=2 delay=10ms depth=0.25 rate=0.4 feedback=0.1 level=0.25

&p: 0.42
: perc degree=&p amp=0.2
: fx degree=&p amp=0.15 cutoff=600+~pad.flt*800 transpose=~vib*0.15

: perc degree=&p amp=0.2
";
    let out = render(source).unwrap();
    assert_eq!(out.channels, 2);
    assert!(out
        .samples
        .iter()
        .all(|s| s.is_finite() && (-1.0..=1.0).contains(s)));
    assert!(out.samples.chunks(2).any(|f| f[0] != f[1]));
}

#[test]
fn local_only_and_global_only_policies_are_enforced() {
    assert!(render("pitch=C4\n: osc\n").is_err());
    assert!(render(": osc sr=8000\n").is_err());
    assert!(render("tie=1\n: osc\n").is_err());
    assert!(render("amp=0.5\n: osc amp=$amp\n").is_ok());
}

#[test]
fn sequence_arithmetic_is_element_wise_and_broadcast() {
    let render = render_ok("bpm=120 step=1b sr=8\n&levels: z0\n: osc pitch=C4 amp=&levels/2\n");
    assert_eq!(render.samples.len(), 8);
    assert!(render.samples[..4].iter().any(|&s| s != 0.0));
    assert!(render.samples[4..].iter().all(|&s| s == 0.0));
}

#[test]
fn pre_selection_audio_is_discarded() {
    assert_selection(
        "bpm=120 step=1b sr=8\n: osc pitch=C4 amp=0.5\n\n: osc pitch=D4 amp=0.5\n/\n: osc pitch=E4 amp=0.5\n",
        "bpm=120 step=1b sr=8\n: osc pitch=E4 amp=0.5\n",
    );
}

#[test]
fn selection_limits_synthesis_work_and_preserves_selected_tails() {
    let setup = "sr=8000 ch=2 step=50ms\n\
                 ~zero: ramp dur=1s from=0 to=1 sync=key\n\
                 ~note: adsr attack=1ms release=20ms\n\
                 ~pan: lfo shape=sine rate=3 sync=free\n\
                 &notes: [C4 E4]\n";
    let selected = ": osc pitch=&notes amp=0.1*~note | pan pos=~pan\n";
    // This command would divide by zero on the first sample if synthesized.
    let excluded = ": osc step=10s amp=0.1/~zero\n";
    for bus in ["", "\n@master:\ngain level=0.8\n\n"] {
        let run = |body: &str| {
            let progress = RecordingProgress::default();
            let source = format!("{setup}{bus}{body}");
            let outcome = render_with_progress(&source, &progress, &NeverShutdown).unwrap();
            let RenderOutcome::Completed(audio) = outcome else {
                panic!("unexpected cancellation");
            };
            assert_eq!(progress.done(), progress.total());
            (audio.samples, progress.total())
        };
        let isolated = run(selected);
        assert_eq!(isolated.0.len(), 2 * 960); // Two 50 ms steps plus 20 ms release.
        let marked = format!("{excluded}/\n{excluded}/\n{selected}.\n{excluded}");
        assert_eq!(run(&marked), isolated);
        assert!(run(&format!("{excluded}/\n.\n{selected}")).0.is_empty());
    }
}

#[test]
fn selected_patterns_keep_sequential_placement() {
    assert_selection(
        "bpm=120 step=1b sr=8\n: osc pitch=C4 amp=0.5\n/\n: osc pitch=C4 amp=0.5\n\n: osc pitch=G4 amp=0.5\n",
        "bpm=120 step=1b sr=8\n: osc pitch=C4 amp=0.5\n\n: osc pitch=G4 amp=0.5\n",
    );
}

#[test]
fn errors_inside_the_selection_still_fail() {
    let err = render("bpm=120 step=1b sr=8\n/\n: osc pitch=C4+&missing\n").unwrap_err();
    assert_eq!(err.line, Some(3));
}

#[test]
fn out_of_range_mix_is_rejected() {
    let err = render("bpm=120 step=1b\n: osc amp=2\n").unwrap_err();
    assert!(err.message.contains("out of range"));
}

#[test]
fn line_continuation_works_end_to_end() {
    let continued =
        render_ok("bpm=120 step=1b sr=8\n&0: 0123\n: osc pitch=C4+&0 \\\n       amp=0.25\n");
    let plain = render_ok("bpm=120 step=1b sr=8\n&0: 0123\n: osc pitch=C4+&0 amp=0.25\n");
    assert_eq!(continued.samples, plain.samples);
}

#[test]
fn dangling_continuation_fails_with_a_line() {
    let err = render("bpm=120 step=1b sr=8\n: osc amp=0.5 \\\n").unwrap_err();
    assert_eq!(err.line, Some(2));
}

#[test]
fn empty_and_global_only_scores_are_empty() {
    let empty = render_ok("");
    assert!(empty.samples.is_empty());
    assert_eq!(empty.sample_rate, 48_000);
    let globals = render_ok("sr=8000 ch=1 scale=minor root=G3 mode=2\n");
    assert!(globals.samples.is_empty());
    assert_eq!(globals.sample_rate, 8000);
    assert_eq!(globals.channels, 1);
}

#[test]
fn non_modulatable_builtins_reject_signals() {
    // A signal reference is only meaningful for pitch, degree, transpose, and
    // amp; using one on an unsupported parameter is a parse error.
    assert!(render(
        "bpm=120 step=1b sr=8\n~env: adsr attack=0s:lin decay=0s:lin sustain=1 release=0s:lin\n: osc step=~env\n"
    )
    .is_err());
    assert!(render(
        "bpm=120 step=1b sr=8\n~env: adsr attack=0s:lin decay=0s:lin sustain=1 release=0s:lin\n: osc dur=~env\n"
    )
    .is_err());
}
#[test]
fn plan_example_groups_five_onsets_into_two_voices() {
    let render = render_ok(
        "bpm=120\nstep=0.25s\nsr=48000\nch=2\n\n&melody: 02468\n&stepsizes: 11111\n&ties: 01101\n\n: osc pitch=C4+&melody \\\n       step=$step*&stepsizes \\\n       dur=0.3s \\\n       tie=&ties \\\n       amp=0.4\n",
    );
    assert_eq!(render.sample_rate, 48000);
    assert_eq!(render.channels, 2);
    // Five 0.25 s steps = 1.25 s of logical time; the final note's 0.3 s
    // release extends the rendered buffer to 1.3 s. `ch=2` interleaves two
    // samples per frame: 1.3 s * 48000 * 2.
    assert_eq!(render.samples.len(), 124_800);
}

#[test]
fn scalar_amp_without_an_envelope_stops_abruptly() {
    let render = render_ok("bpm=120 step=1b sr=8\n: osc pitch=C4 dur=0.25s amp=0.5\n");
    assert_eq!(render.samples.len(), 4);
    assert!(render.samples[2..].iter().all(|&s| s == 0.0));
}

#[test]
fn step_dur_and_tie_sequences_set_the_note_count() {
    let by_step = render_ok("bpm=120 sr=8\n&s: 1111\n: osc step=&s*1b amp=0.5\n");
    assert_eq!(by_step.samples.len(), 16);
    let by_tie = render_ok("bpm=120 sr=8\n&t: 0000\n: osc step=1b tie=&t amp=0.5\n");
    assert_eq!(by_tie.samples.len(), 16);
    let by_dur = render_ok("bpm=120 sr=8\n&d: 1111\n: osc step=1b dur=1b*&d amp=0.5\n");
    assert_eq!(by_dur.samples.len(), 16);
}

#[test]
fn later_untied_notes_resolve_slide_targets_directly() {
    let slid = render_ok(
        "bpm=120 step=1b sr=8\n~s: slide dur=0.25s:lin\n&0: 05\n: osc pitch=~s<C4+&0 amp=0.5\n",
    );
    let plain = render_ok("bpm=120 step=1b sr=8\n&0: 05\n: osc pitch=C4+&0 amp=0.5\n");
    assert_eq!(slid.samples, plain.samples);
}

#[test]
fn tied_slide_targets_update_the_established_signal() {
    let render = render_ok(
        "bpm=120 step=1b sr=8\n~s: slide dur=0.25s:lin\n&t0: 0\n&t: 01\n: osc pitch=~s<C4+&t0 tie=&t amp=0.5\n",
    );
    assert_eq!(render.samples.len(), 8);
}

#[test]
fn tied_scalar_controls_keep_phase_and_change_at_onsets() {
    let render =
        render_ok("bpm=120 step=1b sr=8\n&0: 012\n&t: 011\n: osc pitch=C4+&0 tie=&t amp=0.5\n");
    assert_eq!(render.samples.len(), 12);
    assert!(render.samples.iter().any(|&s| s != 0.0));
}

#[test]
fn multiple_envelopes_are_supported_in_amp() {
    // Two envelopes can be combined; the voice lives to the longest release.
    let render = render_ok(
        "bpm=120 step=1b sr=8\n~e1: adsr attack=0s:lin decay=0s:lin sustain=1 release=0.2s:lin\n~e2: adsr attack=0s:lin decay=0s:lin sustain=1 release=0.5s:lin\n: osc pitch=C4 dur=0.25s amp=~e1*~e2\n",
    );
    // gate 0.25 s + max release 0.5 s = 0.75 s at 8 Hz = 6 samples.
    assert_eq!(render.samples.len(), 6);
}

#[test]
fn slides_coerce_for_both_modulatable_parameters() {
    // Pitch and amp both accept a slide signal with type coercion.
    assert!(render(
        "bpm=120 step=1b sr=8\n~s: slide dur=0.25s:lin\n&0: 05\n&t: 01\n: osc pitch=~s<C4+&0 tie=&t amp=0.5\n"
    )
    .is_ok());
    assert!(render(
        "bpm=120 step=1b sr=8\n~s: slide dur=0.25s:lin\n&0: z0\n&t: 01\n: osc amp=~s>0.5 tie=&t\n"
    )
    .is_ok());
}

// --- Direct MIDI pitch and modulatable transpose ---

#[test]
fn explicit_pitch_is_direct_midi() {
    let named = render_ok("bpm=120 step=1b sr=8\n: osc pitch=C4 amp=0.5\n");
    let numeric = render_ok("bpm=120 step=1b sr=8\n: osc pitch=60 amp=0.5\n");
    assert_eq!(named.samples, numeric.samples);
    // `&0` is a base-36 MIDI value with no implicit A4 offset.
    let slot = render_ok("bpm=120 step=1b sr=8\n&0: 0\n: osc pitch=&0 amp=0.5\n");
    let zero = render_ok("bpm=120 step=1b sr=8\n: osc pitch=0 amp=0.5\n");
    assert_eq!(slot.samples, zero.samples);
}

#[test]
fn omitted_pitch_defaults_to_a4() {
    let omitted = render_ok("bpm=120 step=1b sr=8\n: osc amp=0.5\n");
    let explicit = render_ok("bpm=120 step=1b sr=8\n: osc pitch=A4 amp=0.5\n");
    assert_eq!(omitted.samples, explicit.samples);
}

#[test]
fn transpose_applies_to_degree_and_is_modulatable() {
    // Transposing a degree by 12 semitones equals raising the degree by one
    // octave (seven scale degrees in a major scale).
    let transposed =
        render_ok("bpm=120 step=1b sr=8\n&0: 0\n: osc degree=&0 transpose=12 amp=0.4\n");
    let raised = render_ok("bpm=120 step=1b sr=8\n&0: 0\n: osc degree=&0+7 amp=0.4\n");
    assert_eq!(transposed.samples, raised.samples);
    // An envelope may now drive transpose.
    assert!(render(
        "bpm=120 step=1b sr=8\n~env: adsr attack=0.1s:lin decay=0s:lin sustain=1 release=0.1s:lin\n&0: 0123\n: osc degree=&0 transpose=~env*12 amp=0.4\n"
    )
    .is_ok());
}

// --- Voice lifetime from amp envelopes ---

#[test]
fn voice_lifetime_is_gate_plus_max_release() {
    let sum = render_ok(
        "bpm=120 step=1b sr=8\n~e1: adsr attack=0s:lin decay=0s:lin sustain=1 release=0.2s:lin\n~e2: adsr attack=0s:lin decay=0s:lin sustain=1 release=0.5s:lin\n: osc pitch=C4 dur=0.25s amp=(~e1+~e2)*0.4\n",
    );
    assert_eq!(sum.samples.len(), 6);
    // gate 0.25 s + release 0.4 s = 0.65 s, which rounds to 5 samples.
    let scaled = render_ok(
        "bpm=120 step=1b sr=8\n~e1: adsr attack=0s:lin decay=0s:lin sustain=1 release=0.4s:lin\n: osc pitch=C4 dur=0.25s amp=0.1+~e1*0.4\n",
    );
    assert_eq!(scaled.samples.len(), 5);
}

#[test]
fn pitch_envelopes_do_not_extend_the_voice_by_themselves() {
    let plain = render_ok(
        "bpm=120 step=1b sr=8\n~env: adsr attack=0.1s:lin decay=0s:lin sustain=1 release=0.5s:lin\n: osc pitch=C4+~env*12 amp=0.5\n",
    );
    // Logical end 0.5 s (4 samples); the pitch envelope must not extend it.
    assert_eq!(plain.samples.len(), 4);
    // With an amp envelope, the pitch envelope keeps evaluating through the
    // release tail.
    let extended = render_ok(
        "bpm=120 step=1b sr=8\n~env: adsr attack=0.1s:lin decay=0s:lin sustain=1 release=0.5s:lin\n~amp: adsr attack=0s:lin decay=0s:lin sustain=1 release=0.5s:lin\n: osc pitch=C4+~env*12 amp=~amp\n",
    );
    assert_eq!(extended.samples.len(), 8);
}

#[test]
fn one_shot_envelope_longer_than_gate_extends_the_buffer() {
    // Logical step 0.1 s; a one-shot decay of 0.5 s rings the voice out to
    // 0.5 s (4 samples), past the logical end.
    let render =
        render_ok("bpm=120 step=0.1s sr=8\n~pluck: env decay=0.5s\n: osc pitch=C4 amp=~pluck\n");
    assert_eq!(render.samples.len(), 4);
    assert!(render.samples.iter().any(|&s| s != 0.0));

    // A tiny positive `dur` rounds the gate to zero samples but still rings
    // out to the one-shot duration.
    let tiny = render_ok(
        "bpm=120 step=0.1s sr=8\n~pluck: env decay=0.5s\n: osc pitch=C4 dur=0.01s amp=~pluck\n",
    );
    assert_eq!(tiny.samples.len(), 4);
}

#[test]
fn one_shot_envelope_shorter_than_gate_keeps_the_voice_alive() {
    // A 0.2 s one-shot inside a 1 s gate stays until the gate, silent
    // after the one-shot finishes.
    let render = render_ok(
        "bpm=120 step=0.1s sr=8\n~pluck: env decay=0.2s\n: osc pitch=C4 dur=1s amp=~pluck\n",
    );
    assert_eq!(render.samples.len(), 8);
    assert!(
        render.samples[2..].iter().all(|&s| s == 0.0),
        "{:?}",
        render.samples
    );
}

#[test]
fn mixed_one_shot_and_gated_envelopes_extend_to_the_maximum() {
    // Gate 0.1 s; one-shot 0.5 s; gated 0.1 + 0.25 s. The voice lives until
    // the maximum, 0.5 s (4 samples).
    let render = render_ok(
        "bpm=120 step=0.1s sr=8\n~pluck: env decay=0.5s\n~pad: env decay=0.1s sustain=0.5 release=0.25s\n: osc pitch=C4 amp=(~pluck+~pad)*0.4\n",
    );
    assert_eq!(render.samples.len(), 4);
}

#[test]
fn one_shot_amp_in_a_block_gain_extends_the_voice() {
    // Forwarding a one-shot envelope via `$amp` into `gain level` extends
    // the voice to 0.5 s (4 samples).
    let via_amp = render_ok(
        "bpm=120 step=0.1s sr=8\n~pluck: env decay=0.5s\nblk:\nosc wave=sine pitch=$pitch\ngain level=$amp*0.5\n\n: blk pitch=C4 amp=~pluck\n",
    );
    assert_eq!(via_amp.samples.len(), 4);
    assert!(via_amp.samples.iter().any(|&s| s != 0.0));

    // The block's `gain level` may also reference the envelope directly.
    let direct = render_ok(
        "bpm=120 step=0.1s sr=8\n~pluck: env decay=0.5s\nblk:\nosc wave=sine pitch=$pitch\ngain level=~pluck*0.5\n\n: blk pitch=C4 amp=1\n",
    );
    assert_eq!(direct.samples.len(), 4);
    assert_eq!(direct.samples, via_amp.samples);

    // A block that ignores the one-shot amp stays at the gate (one sample).
    let unused = render_ok(
        "bpm=120 step=0.1s sr=8\n~pluck: env decay=0.5s\nfixed:\nosc wave=sine pitch=$pitch\ngain level=0.2\n\n: fixed pitch=C4 amp=~pluck\n",
    );
    assert_eq!(unused.samples.len(), 1);
}

#[test]
fn one_shot_envelope_outside_amp_does_not_extend_the_voice() {
    for param in ["pitch=C4+~pluck*12", "transpose=~pluck*12"] {
        let render = render_ok(&format!(
            "bpm=120 step=0.1s sr=8\n~pluck: env decay=0.5s\n: osc {param} amp=0.5\n"
        ));
        assert_eq!(render.samples.len(), 1, "{param}");
    }
}

#[test]
fn tied_notes_do_not_retrigger_a_one_shot_envelope() {
    // Two tied notes over 1 s; the one-shot triggers once at the first
    // onset and matches a single 1 s note sample-for-sample.
    let tied = render_ok(
        "bpm=120 step=0.5s sr=8\n~pluck: env decay=1s\n&t: 01\n: osc pitch=C4 tie=&t amp=~pluck\n",
    );
    let single = render_ok(
        "bpm=120 step=0.5s sr=8\n~pluck: env decay=1s\n: osc pitch=C4 dur=1s amp=~pluck\n",
    );
    assert_eq!(tied.samples.len(), 8);
    assert_eq!(tied.samples, single.samples);

    // A shorter 0.5 s one-shot finishes before the tied onset and stays
    // silent across the second note rather than retriggering.
    let short = render_ok(
        "bpm=120 step=0.5s sr=8\n~pluck: env decay=0.5s\n&t: 01\n: osc pitch=C4 tie=&t amp=~pluck\n",
    );
    assert_eq!(short.samples.len(), 8);
    assert!(short.samples[..4].iter().any(|&s| s != 0.0));
    assert!(short.samples[4..].iter().all(|&s| s == 0.0));
}

// --- Division by zero and non-finite results ---

#[test]
fn pure_scalar_division_by_zero_fails_eagerly() {
    assert!(render("bpm=120 step=1b sr=8\n: osc pitch=. amp=1/0\n").is_err());
    assert!(render("bpm=120 step=1b sr=8\n&rest: .\n: osc pitch=&rest+1/0 amp=0.5\n").is_err());
    assert!(render("bpm=120 step=1b sr=8\n&zero: 0\n: osc pitch=. amp=&zero/&zero\n").is_err());
}

#[test]
fn mixed_division_by_a_pure_zero_fails_eagerly() {
    let env = "~env: adsr attack=0s:lin decay=0s:lin sustain=1 release=0s:lin";
    assert!(render(&format!(
        "bpm=120 step=1b sr=8\n{env}\n: osc pitch=C4 amp=~env/0\n"
    ))
    .is_err());
    assert!(render(&format!(
        "bpm=120 step=1b sr=8\n{env}\n&zero: 0\n: osc pitch=C4 amp=~env/&zero\n"
    ))
    .is_err());
}

#[test]
fn per_sample_division_by_zero_is_reported() {
    // The envelope starts at 0, so the division fails at sample 0.
    let err = render(
        "bpm=120 step=1b sr=8\n~env: adsr attack=1s:lin decay=0s:lin sustain=1 release=0s:lin\n: osc pitch=C4 amp=0.5/~env\n",
    )
    .unwrap_err();
    assert!(err.message.contains("division by zero"), "{}", err.message);
    // Keeping the denominator positive succeeds.
    assert!(render(
        "bpm=120 step=1b sr=8\n~env: adsr attack=1s:lin decay=0s:lin sustain=1 release=0s:lin\n: osc pitch=C4 amp=0.5/(1+~env)\n"
    )
    .is_ok());
}

// --- Independent tied rests ---

#[test]
fn tied_rests_hold_each_parameter_independently() {
    // `&t` is a rest on the tied step, so transpose holds while pitch moves.
    assert!(render(
        "bpm=120 step=1b sr=8\n&p: 05\n&t: 5.\n&ties: 01\n: osc pitch=C4+&p transpose=&t tie=&ties amp=0.4\n"
    )
    .is_ok());
    // `&p` is a rest on the tied step, so pitch holds while transpose moves.
    assert!(render(
        "bpm=120 step=1b sr=8\n&p: 0.\n&t: 05\n&ties: 01\n: osc pitch=C4+&p transpose=&t tie=&ties amp=0.4\n"
    )
    .is_ok());
}

#[test]
fn untied_transpose_or_pitch_rest_starts_no_voice() {
    // Both untied steps are rests, so the whole command is silent.
    let render =
        render_ok("bpm=120 step=1b sr=8\n&p: 7.\n&t: .5\n: osc pitch=C4+&p transpose=&t amp=0.4\n");
    assert!(render.samples.iter().all(|&sample| sample == 0.0));
}

#[test]
fn tied_rest_holds_slot_while_envelope_advances() {
    assert!(render(
        "bpm=120 step=1b sr=8\n~env: adsr attack=0.1s:lin decay=0s:lin sustain=1 release=0.1s:lin\n&p: 0.\n&ties: 01\n: osc pitch=C4+&p+~env*12 tie=&ties dur=0.5s amp=0.4\n"
    )
    .is_ok());
}

// --- Slides inside expressions ---

#[test]
fn multiple_slides_in_one_expression_are_independent() {
    assert!(render(
        "bpm=120 step=1b sr=8\n~s1: slide dur=0.25s:lin\n~s2: slide dur=0.25s:lin\n&a: 05\n&b: 70\n&t: 01\n: osc pitch=~s1<&a+~s2<&b tie=&t amp=0.4\n"
    )
    .is_ok());
}

#[test]
fn zero_gate_slide_holds_its_target_through_the_release_tail() {
    let prefix = "bpm=120 sr=8\n~amp: adsr attack=0s:lin decay=0s:lin sustain=1 release=0.5s:lin\n~s: slide dur=0.1s:lin\n";
    let slid = render_ok(&format!("{prefix}: osc step=0.01s pitch=~s<C4 amp=~amp\n"));
    let scalar = render_ok(&format!("{prefix}: osc step=0.01s pitch=C4 amp=~amp\n"));
    assert_eq!(slid.samples, scalar.samples);
    assert!(slid.samples.iter().any(|&sample| sample != 0.0));
}

// --- Note literals, signals, and variables in signal expressions ---

#[test]
fn note_literals_are_only_allowed_in_pitch() {
    assert!(render("bpm=120 step=1b sr=8\n: osc amp=C4\n").is_err());
    assert!(render("bpm=120 step=1b sr=8\n: osc transpose=C4\n").is_err());
    let env = "~env: adsr attack=0s:lin decay=0s:lin sustain=1 release=0s:lin";
    for pitch in ["C4", "~env*12+C4", "C4-1", "C-4", "db3+~env*2"] {
        assert!(
            render(&format!(
                "bpm=120 step=1b sr=8\n{env}\n: osc pitch={pitch} amp=0.2\n"
            ))
            .is_ok(),
            "pitch={pitch}"
        );
    }
}

#[test]
fn signal_kinds_are_validated() {
    // An envelope cannot take a slide operator, and a slide needs one.
    assert!(render(
        "bpm=120 step=1b sr=8\n~env: adsr attack=0s:lin decay=0s:lin sustain=1 release=0s:lin\n: osc pitch=~env<C4 amp=0.5\n"
    )
    .is_err());
    assert!(
        render("bpm=120 step=1b sr=8\n~s: slide dur=0.1s:lin\n: osc pitch=~s amp=0.5\n").is_err()
    );
}

#[test]
fn variables_expand_into_signal_expressions() {
    assert!(render(
        "bpm=120 step=1b sr=8\n~env: adsr attack=0.1s:lin decay=0s:lin sustain=1 release=0.1s:lin\nmod=~env*12\n: osc pitch=C4+$mod amp=~env\n"
    )
    .is_ok());
}

#[test]
fn signal_slots_participate_in_pattern_fill() {
    // `&vel` appears only inside `~env*&vel`, but still sets the note count.
    let render = render_ok(
        "bpm=120 sr=8\n&vel: 0z\n~env: adsr attack=0s:lin decay=0s:lin sustain=1 release=0s:lin\n: osc pitch=C4 amp=~env*&vel\n",
    );
    assert_eq!(render.samples.len(), 8);
}

// --- Review regression tests ---

#[test]
fn crush_bits_works_inside_block() {
    let r = render_ok(
        "sr=8000 bpm=120 step=0.1s\ncr:\nosc wave=saw\ncrush rate=2000 bits=4 mix=1\ngain level=0.3\n\n: cr pitch=C4\n",
    );
    assert!(r.samples.iter().any(|&s| s != 0.0));
}

#[test]
fn filter_works_post_bus_and_tracks_transpose() {
    // Post-bus filter without `track=` must succeed.
    let post = render_ok(
        "sr=8000 bpm=120 step=0.1s\npf:\nosc wave=saw\ngain level=0.2\nbus tail=0s\nfilter type=lp12 freq=800\n\n: pf pitch=C4\n",
    );
    assert!(post.samples.iter().any(|&s| s != 0.0));

    // Pre-bus `filter track=1` must track `transpose` as well as `pitch`.
    let low = render_ok(
        "sr=8000 bpm=120 step=0.1s\ntf:\nosc wave=saw pitch=C3\nfilter type=lp12 freq=300 track=1\ngain level=0.3\n\n: tf pitch=C4 transpose=0\n",
    );
    let high = render_ok(
        "sr=8000 bpm=120 step=0.1s\ntf:\nosc wave=saw pitch=C3\nfilter type=lp12 freq=300 track=1\ngain level=0.3\n\n: tf pitch=C4 transpose=24\n",
    );
    let rms = |s: &[f64]| (s.iter().map(|v| v * v).sum::<f64>() / s.len() as f64).sqrt();
    assert!(
        rms(&high.samples) > rms(&low.samples) * 1.1,
        "transposed key tracking had no effect: {} vs {}",
        rms(&high.samples),
        rms(&low.samples)
    );
}

#[test]
fn bus_tail_uses_command_sample_rate() {
    // At sr=1000, a 0.1s note with a 0.2s tail ceiling must cap at ~300
    // samples, never inflating to 48000-Hz sample counts (~9600 samples).
    let r = render_ok(
        "sr=1000 ch=1 bpm=120 step=0.1s\ndel:\nosc wave=sine\ngain level=0.2\nbus tail=0.2s\ndelay type=stereo time=50ms feedback=0.95 mix=0.5\n\n: del pitch=A4\n",
    );
    assert!(
        r.samples.len() <= 300,
        "tail cap used stale sample rate: {} samples",
        r.samples.len()
    );
    assert!(r.samples.len() > 150, "tail was unexpectedly short");
}

#[test]
fn osc_phase_expands_free_from_default_or_variable() {
    let r = render_ok(
        "sr=8000 bpm=120 step=0.05s\np:\nosc wave=sine phase=${ph=free}\ngain level=0.2\n\n: p pitch=A4\n",
    );
    assert!(r.samples.iter().any(|&s| s != 0.0));
    // Deterministic `phase=free` starts at a nonzero phase on voice 0.
    assert!(r.samples[0].abs() > 1e-6);
}

#[test]
fn unused_command_amp_envelope_does_not_extend_block_voice() {
    // Block ignores `$amp`; command `amp=~env` must not extend voice end.
    let unused = render_ok(
        "sr=100 bpm=120 step=0.1s\n~env: adsr attack=0s:lin decay=0s:lin sustain=1 release=0.5s:lin\nfixed:\nosc wave=sine\ngain level=0.2\n\n: fixed pitch=A4 amp=~env\n",
    );
    assert_eq!(unused.samples.len(), 10);

    // Block references `$amp` in `gain level=$amp`; voice extends by 0.5s.
    let used = render_ok(
        "sr=100 bpm=120 step=0.1s\n~env: adsr attack=0s:lin decay=0s:lin sustain=1 release=0.5s:lin\nuses_amp:\nosc wave=sine\ngain level=$amp*0.2\n\n: uses_amp pitch=A4 amp=~env\n",
    );
    assert_eq!(used.samples.len(), 60);
}

#[test]
fn runtime_non_finite_mod_fails() {
    let big = format!("1{}", "0".repeat(100));
    let score = format!(
        "sr=100 ch=1 bpm=120 step=0.1s\nbig={big}\n~env: adsr attack=0s:lin decay=0s:lin sustain=1 release=0s:lin\nboom:\nosc wave=pulse pw=(~env*$big)*(~env*$big)*(~env*$big)*(~env*$big)\ngain level=0.2\n\n: boom pitch=A4\n"
    );
    let err = render(&score).unwrap_err();
    assert!(err.message.contains("non-finite"), "{}", err.message);
}

#[test]
fn block_local_assignment_error_reports_assignment_line() {
    let err = render(
        "sr=100 ch=1 bpm=120 step=0.1s\nb:\nosc wave=sine\nbad=$missing\ngain level=$bad\n\n: b pitch=A4\n",
    )
    .unwrap_err();
    assert_eq!(
        err.line,
        Some(4),
        "got line {:?}: {}",
        err.line,
        err.message
    );
}

// --- Modular routing: taps, feedback, CV, buses, sidechaining ---

/// Compare two renders over their common prefix.
fn assert_prefix_eq(a: &Render, b: &Render, tolerance: f64) {
    assert_eq!(a.sample_rate, b.sample_rate);
    assert_eq!(a.channels, b.channels);
    let n = a.samples.len().min(b.samples.len());
    assert!(n > 0, "empty render");
    for index in 0..n {
        assert!(
            (a.samples[index] - b.samples[index]).abs() <= tolerance,
            "sample {}: {} vs {}",
            index,
            a.samples[index],
            b.samples[index]
        );
    }
}

#[test]
fn taps_bind_and_modulate_at_audio_rate() {
    // `>x` peeks, leaving the oscillator on the stack for the filter; the
    // tap drives the cutoff.
    let out = render(
        "sr=8000 ch=1 bpm=120 step=1b\nblk:\nosc pitch=$pitch >x\ngain level=$amp\nfilter freq=800+$x*400\n\n: blk pitch=C4 amp=0.3\n",
    )
    .unwrap();
    assert!(out.samples.iter().all(|s| s.is_finite() && s.abs() <= 1.0));
}

#[test]
fn tap_pop_consumes_and_re_tapping_shadows() {
    // The second `>p` binds `$p` to the second oscillator for later lines,
    // while the second oscillator's own pitch reads the first tap.
    let out = render(
        "sr=8000 ch=1 bpm=120 step=1b\nblk:\nosc pitch=$pitch >p\nosc pitch=$p+12 >p\nadd\ngain level=$amp*0.2\n\n: blk pitch=C4 amp=0.3\n",
    )
    .unwrap();
    assert!(!out.samples.is_empty());
    // A `>>` tap removes its value, so the block still leaves one signal.
    assert!(render(
        "sr=8000 ch=1 bpm=120 step=1b\nblk:\nosc pitch=$pitch >>p\n$p\ngain level=$amp*0.2\n\n: blk pitch=C4 amp=0.3\n",
    )
    .is_ok());
}

#[test]
fn signal_push_preserves_stereo_and_downsamples_in_scalars() {
    // A bare `$tap` push keeps the full stereo frame; in a scalar signal
    // expression the tap is the mono downmix.
    let stereo = render(
        "sr=8000 ch=2 bpm=120 step=1b\nblk:\nosc pitch=$pitch >x\npan pos=1\n$x\nadd\ngain level=$amp*0.2\n\n: blk pitch=C4 amp=0.3\n",
    )
    .unwrap();
    assert!(stereo.samples.iter().all(|s| s.is_finite()));
    // The pushed tap preserves both channels of the pre-pan oscillator.
    assert!(stereo.samples.iter().any(|s| *s != 0.0));
}

#[test]
fn taps_reject_scalar_and_post_bus_use() {
    let err = render("blk:\nosc >x\ndelay spread=$x\n\n: blk\n").unwrap_err();
    assert!(
        err.message.contains("scalar value is required"),
        "{}",
        err.message
    );
    let err = render("blk:\nosc >x\nbus\ngain level=$x\n\n: blk\n").unwrap_err();
    assert!(
        err.message.contains("pre-bus signal taps"),
        "{}",
        err.message
    );
    let err = render("blk:\nosc >x\nbus\n$x\ngain level=1\n\n: blk\n").unwrap_err();
    assert!(
        err.message.contains("pre-bus signal taps"),
        "{}",
        err.message
    );
}

#[test]
fn feedback_reads_the_previous_sample() {
    // A square LFO at rate 0 is a constant +1; `<x` reads the previous
    // sample, so sample 0 is silence and every later sample is 0.5.
    let out = render(
        "sr=8000 ch=1 bpm=120 step=1b\nblk:\nlfo shape=square rate=0 >>x\n<x\ngain level=0.5\n\n: blk pitch=C4 amp=1\n",
    )
    .unwrap();
    assert_eq!(out.samples[0], 0.0);
    assert!((out.samples[1] - 0.5).abs() < 1e-12);
    assert!((out.samples[100] - 0.5).abs() < 1e-12);
}

#[test]
fn env_through_a_tap_preserves_voice_lifetime() {
    // `~e` flows through `slew` into a tap, and `gain level=$e` must still
    // observe the envelope's release so the voice rings for 1.0 s.
    let out = render(
        "sr=8000 ch=1 bpm=120 step=1b\n~e: env decay=0.05s sustain=0 release=0.5s:lin\n\nblk:\nosc pitch=$pitch\n~e\nslew rise=0s fall=0s >>e\ngain level=$e\n\n: blk pitch=C4 amp=1\n",
    )
    .unwrap();
    // gate (0.5 s) + release (0.5 s) = 8000 samples.
    assert!(
        (7900..=8100).contains(&out.samples.len()),
        "len {}",
        out.samples.len()
    );
}

#[test]
fn tap_suffix_parse_and_compile_errors() {
    // At most one suffix, no standalone suffix, and no timing builtins.
    assert!(render("blk:\nosc >a >b\n\n: blk\n").is_err());
    assert!(render("blk:\n>a\n\n: blk\n").is_err());
    assert!(render("blk:\nosc >bpm\n\n: blk\n").is_err());
    let err = render("blk:\nosc\nbus >a\n\n: blk\n").unwrap_err();
    assert!(err.message.contains("tap suffix"), "{}", err.message);
}

#[test]
fn routing_parse_and_compile_errors() {
    assert!(render("sr=8000 ch=2\n: osc >>@a >>@b\n").is_err());
    assert!(render("sr=8000 ch=2\n: osc >>@a*0.5\n").is_err());
    let err = render("sr=8000 ch=2\n: osc >@a >@a\n").unwrap_err();
    assert!(err.message.contains("duplicate send"), "{}", err.message);
    let err = render("blk:\n@master\ngain level=1\n\n: blk\n").unwrap_err();
    assert!(err.message.contains("@master"), "{}", err.message);
}

#[test]
fn buses_can_be_read_in_a_post_bus_section() {
    let out = render(
        "sr=8000 ch=2 bpm=120 step=1b\n: osc pitch=C2 amp=0.5 >>@kick\n\nblk:\nosc pitch=$pitch\nbus\n@kick >>k\ngain level=0.2\n\n: blk pitch=C4 amp=1\n",
    );
    assert!(out.is_ok(), "{:?}", out.err());
}

#[test]
fn lfo_signal_can_be_processed_and_tapped() {
    let out = render(
        "sr=8000 ch=1 bpm=120 step=1b\n~v: lfo shape=sine rate=2\n\nblk:\n~v\nslew rise=0s fall=0s >>t\nosc pitch=$pitch+$t*2\ngain level=$amp*0.2\n\n: blk pitch=C4 amp=1\n",
    );
    assert!(out.is_ok(), "{:?}", out.err());
    assert!(out
        .unwrap()
        .samples
        .iter()
        .all(|s| s.is_finite() && s.abs() <= 0.2001));
}

#[test]
fn feedback_differentiator_uses_the_write_before_it() {
    // `>x` before `<x` reads the previous oscillator sample even though the
    // write happens first.
    let out = render(
        "sr=8000 ch=1 bpm=120 step=1b\nblk:\nosc pitch=$pitch >x\n<x\nsub\ngain level=$amp*0.1\n\n: blk pitch=C4 amp=1\n",
    )
    .unwrap();
    assert!(out.samples.iter().all(|s| s.is_finite()));
    assert!(out.samples.iter().any(|s| *s != 0.0));
}

#[test]
fn taps_flow_into_sub_blocks_via_expansion() {
    let out = render(
        "sr=8000 ch=1 bpm=120 step=1b\nhelper:\ngain level=$g\n\nblk:\nosc pitch=$pitch >o\nhelper g=$o\ngain level=$amp*0.1\n\n: blk pitch=C4 amp=1\n",
    );
    assert!(out.is_ok(), "{:?}", out.err());
    // A tap created inside a sub-block does not leak to the caller.
    let err = render(
        "sr=8000 ch=1 bpm=120 step=1b\nhelper:\ngain level=0.5 >inner\n\nblk:\nosc pitch=$pitch\nhelper\ngain level=$inner\n\n: blk pitch=C4 amp=1\n",
    )
    .unwrap_err();
    assert!(
        err.message.contains("undefined variable"),
        "{}",
        err.message
    );
}

#[test]
fn unmatched_feedback_is_rejected() {
    let err = render("blk:\nosc\n<x\n\n: blk\n").unwrap_err();
    assert!(err.message.contains("feedback"), "{}", err.message);
    assert_eq!(err.line, Some(3));
}

#[test]
fn block_lfo_word_renders_all_shapes() {
    for shape in ["sine", "tri", "saw", "square", "rand.step", "rand.smooth"] {
        let source = format!(
            "sr=8000 ch=1 bpm=120 step=1b\nblk:\nlfo shape={shape} rate=4 phase=free seed=3\ngain level=$amp*0.3\n\n: blk pitch=C4 amp=1\n"
        );
        let out = render(&source).unwrap();
        assert!(!out.samples.is_empty(), "{shape}");
        assert!(
            out.samples
                .iter()
                .all(|s| s.is_finite() && s.abs() <= 0.3001),
            "{shape}"
        );
    }
}

#[test]
fn block_lfo_rate_is_modulated() {
    let constant = render(
        "sr=8000 ch=1 bpm=120 step=1b\nblk:\nlfo shape=saw rate=2\ngain level=$amp\n\n: blk pitch=C4 amp=0.3\n",
    )
    .unwrap();
    let modulated = render(
        "sr=8000 ch=1 bpm=120 step=1b\n~e: adsr attack=0.05s decay=0.05s sustain=0.5 release=0.05s\n\nblk:\nlfo shape=saw rate=2+~e*8\ngain level=$amp\n\n: blk pitch=C4 amp=0.3\n",
    )
    .unwrap();
    assert_ne!(constant.samples, modulated.samples);
    assert!(modulated.samples.iter().all(|s| s.is_finite()));
}

#[test]
fn osc_square_is_a_pulse_alias() {
    let pulse = render_ok("bpm=120 step=1b sr=8000\n: osc wave=pulse pitch=C4 pw=0.3 amp=0.5\n");
    let square = render_ok("bpm=120 step=1b sr=8000\n: osc wave=square pitch=C4 pw=0.3 amp=0.5\n");
    assert_eq!(pulse.samples, square.samples);
}

#[test]
fn lfo_square_is_a_pulse_alias_in_both_interfaces() {
    // Named signal declaration: `shape=square` and `shape=pulse` are identical.
    let named_pulse = render_ok(
        "bpm=120 step=1b sr=8000\n~l: lfo shape=pulse rate=2 pw=0.3\n: osc pitch=C4 amp=0.5 transpose=~l\n",
    );
    let named_square = render_ok(
        "bpm=120 step=1b sr=8000\n~l: lfo shape=square rate=2 pw=0.3\n: osc pitch=C4 amp=0.5 transpose=~l\n",
    );
    assert_eq!(named_pulse.samples, named_square.samples);

    // Stateful DSP block word: `shape=square` and `shape=pulse` are identical.
    let block_pulse = render(
        "sr=8000 ch=1 bpm=120 step=1b\nblk:\nlfo shape=pulse rate=2 pw=0.3\ngain level=$amp*0.3\n\n: blk pitch=C4 amp=1\n",
    )
    .unwrap();
    let block_square = render(
        "sr=8000 ch=1 bpm=120 step=1b\nblk:\nlfo shape=square rate=2 pw=0.3\ngain level=$amp*0.3\n\n: blk pitch=C4 amp=1\n",
    )
    .unwrap();
    assert_eq!(block_pulse.samples, block_square.samples);
}

#[test]
fn named_lfo_pulse_width_defaults_and_clamps() {
    let base = "bpm=120 step=1b sr=8000\n~l: lfo shape=pulse rate=2 pw={pw}\n: osc pitch=C4 amp=0.5 transpose=~l*2\n";
    let render_pw = |pw: &str| render_ok(&base.replace("{pw}", pw));

    // An explicit out-of-range value clamps to the shared `0.01..=0.99` range.
    assert_eq!(render_pw("-5").samples, render_pw("0.01").samples);
    assert_eq!(render_pw("5").samples, render_pw("0.99").samples);
    assert_ne!(render_pw("0.25").samples, render_pw("0.75").samples);

    // `pw` is ignored for non-pulse shapes.
    let sine =
        "bpm=120 step=1b sr=8000\n~l: lfo shape=sine rate=2 pw={pw}\n: osc pitch=C4 amp=0.5 transpose=~l*2\n";
    assert_eq!(
        render_ok(&sine.replace("{pw}", "0.25")).samples,
        render_ok(&sine.replace("{pw}", "0.75")).samples
    );
}

#[test]
fn named_lfo_pulse_width_matches_default_when_unspecified() {
    let unspecified =
        render_ok("bpm=120 step=1b sr=8000\n~l: lfo shape=pulse rate=2\n: osc pitch=C4 amp=0.5 transpose=~l*2\n");
    let explicit =
        render_ok("bpm=120 step=1b sr=8000\n~l: lfo shape=pulse rate=2 pw=0.5\n: osc pitch=C4 amp=0.5 transpose=~l*2\n");
    assert_eq!(unspecified.samples, explicit.samples);
}

#[test]
fn block_lfo_pulse_width_is_modulated_per_sample() {
    let constant = render(
        "sr=8000 ch=1 bpm=120 step=1b\nblk:\nlfo shape=pulse rate=4 pw=0.5\ngain level=$amp*0.3\n\n: blk pitch=C4 amp=1\n",
    )
    .unwrap();
    let modulated = render(
        "sr=8000 ch=1 bpm=120 step=1b\n~e: adsr attack=0.05s decay=0.05s sustain=0.5 release=0.05s\n\nblk:\nlfo shape=pulse rate=4 pw=0.5+~e*0.4\ngain level=$amp*0.3\n\n: blk pitch=C4 amp=1\n",
    )
    .unwrap();
    assert_ne!(constant.samples, modulated.samples);
    assert!(modulated
        .samples
        .iter()
        .all(|s| s.is_finite() && s.abs() <= 0.3001));

    // Pulse width is a no-op on the non-pulse shapes in the block interface too.
    let saw_a = render(
        "sr=8000 ch=1 bpm=120 step=1b\nblk:\nlfo shape=saw rate=4 pw=0.25\ngain level=$amp*0.3\n\n: blk pitch=C4 amp=1\n",
    )
    .unwrap();
    let saw_b = render(
        "sr=8000 ch=1 bpm=120 step=1b\nblk:\nlfo shape=saw rate=4 pw=0.75\ngain level=$amp*0.3\n\n: blk pitch=C4 amp=1\n",
    )
    .unwrap();
    assert_eq!(saw_a.samples, saw_b.samples);
}

#[test]
fn osc_bandlimit_defaults_validates_and_is_a_noop_when_unaffected() {
    // Default equals an explicit `bandlimit=polyblep`.
    let default = render_ok("bpm=120 step=1b sr=8000\n: osc wave=saw pitch=C4 amp=0.5\n");
    let polyblep =
        render_ok("bpm=120 step=1b sr=8000\n: osc wave=saw pitch=C4 amp=0.5 bandlimit=polyblep\n");
    assert_eq!(default.samples, polyblep.samples);

    // `none` is accepted and changes the band-limited shapes.
    let none =
        render_ok("bpm=120 step=1b sr=8000\n: osc wave=saw pitch=C4 amp=0.5 bandlimit=none\n");
    assert_ne!(default.samples, none.samples);

    // Harmless for waveforms whose output the setting cannot affect.
    for wave in ["sine", "noise", "pink", "brown"] {
        let limited = render_ok(&format!(
            "bpm=120 step=1b sr=8000\n: osc wave={wave} pitch=C4 amp=0.5 seed=7 bandlimit=polyblep\n"
        ));
        let raw = render_ok(&format!(
            "bpm=120 step=1b sr=8000\n: osc wave={wave} pitch=C4 amp=0.5 seed=7 bandlimit=none\n"
        ));
        assert_eq!(limited.samples, raw.samples, "{wave}");
    }

    // Unknown values are line-aware compile errors.
    let err =
        render("bpm=120 step=1b sr=8000\n\n: osc wave=saw pitch=C4 bandlimit=bogus\n").unwrap_err();
    assert!(
        err.message.contains("unknown oscillator bandlimit"),
        "{}",
        err.message
    );
    assert_eq!(err.line, Some(3));

    // `bandlimit` is an `osc` option only; `lfo` rejects it.
    let err =
        render("bpm=120 step=1b sr=8000\nblk:\nlfo shape=sine rate=1 bandlimit=none\ngain level=$amp\n\n: blk pitch=C4 amp=0.5\n")
            .unwrap_err();
    assert!(err.message.contains("unknown parameter"), "{}", err.message);
}

#[test]
fn slew_bypasses_at_zero_and_follow_stays_bounded() {
    let bypass = render(
        "sr=8000 ch=1 bpm=120 step=1b\nblk:\nosc pitch=$pitch\nslew rise=0s fall=0s\ngain level=$amp*0.3\n\n: blk pitch=C4 amp=1\n",
    )
    .unwrap();
    let plain = render(
        "sr=8000 ch=1 bpm=120 step=1b\nblk:\nosc pitch=$pitch\ngain level=$amp*0.3\n\n: blk pitch=C4 amp=1\n",
    )
    .unwrap();
    assert_prefix_eq(&bypass, &plain, 1e-12);

    let followed = render(
        "sr=8000 ch=1 bpm=120 step=1b\nblk:\nosc pitch=$pitch\nfollow attack=1ms release=20ms\ngain level=$amp*0.3\n\n: blk pitch=C4 amp=1\n",
    )
    .unwrap();
    assert!(followed
        .samples
        .iter()
        .all(|s| s.is_finite() && *s >= -1e-9 && s.abs() <= 0.3001));
}

#[test]
fn sh_latches_a_sampled_value() {
    // `sh` holds the input, so with a constant input it stays constant.
    let out = render(
        "sr=8000 ch=1 bpm=120 step=1b\nblk:\nosc pitch=$pitch\nlfo shape=square rate=4\nsh threshold=0\ngain level=$amp*0.3\n\n: blk pitch=C4 amp=1\n",
    )
    .unwrap();
    assert!(out
        .samples
        .iter()
        .all(|s| s.is_finite() && s.abs() <= 0.3001));
}

#[test]
fn exclusive_route_replaces_master() {
    let routed = render(
        "sr=8000 ch=2 bpm=120 step=1b\n@drums:\ngain level=0.5\n\n: osc pitch=C4 amp=0.4 >>@drums\n",
    )
    .unwrap();
    let reference = render("sr=8000 ch=2 bpm=120 step=1b\n: osc pitch=C4 amp=0.2\n").unwrap();
    assert_prefix_eq(&routed, &reference, 1e-9);
}

#[test]
fn parallel_send_scales_a_copy() {
    let sent = render(
        "sr=8000 ch=2 bpm=120 step=1b\n@dub:\ngain level=1\n\n: osc pitch=C4 amp=0.2 >@dub*0.5\n",
    )
    .unwrap();
    let reference = render("sr=8000 ch=2 bpm=120 step=1b\n: osc pitch=C4 amp=0.3\n").unwrap();
    assert_prefix_eq(&sent, &reference, 1e-9);
}

#[test]
fn master_processing_attenuates_the_mix() {
    let processed = render(
        "sr=8000 ch=2 bpm=120 step=1b\n@master:\ngain level=0.5\n\n: osc pitch=C4 amp=0.8\n",
    )
    .unwrap();
    let reference = render("sr=8000 ch=2 bpm=120 step=1b\n: osc pitch=C4 amp=0.4\n").unwrap();
    assert_prefix_eq(&processed, &reference, 1e-9);
}

#[test]
fn send_word_sends_a_modulated_copy() {
    let sent = render(
        "sr=8000 ch=2 bpm=120 step=1b\n@dub:\ngain level=1\n\nblk:\nosc pitch=$pitch\ngain level=$amp\nbus\nsend to=@dub level=0.5\ngain level=1\n\n: blk pitch=C4 amp=0.2\n",
    )
    .unwrap();
    let reference = render("sr=8000 ch=2 bpm=120 step=1b\n: osc pitch=C4 amp=0.3\n").unwrap();
    assert_prefix_eq(&sent, &reference, 1e-9);
}

#[test]
fn bus_blocks_chain() {
    let chained = render(
        "sr=8000 ch=2 bpm=120 step=1b\n@drums: >>@sub\ngain level=0.5\n\n@sub:\ngain level=0.5\n\n: osc pitch=C4 amp=0.8 >>@drums\n",
    )
    .unwrap();
    let reference = render("sr=8000 ch=2 bpm=120 step=1b\n: osc pitch=C4 amp=0.2\n").unwrap();
    assert_prefix_eq(&chained, &reference, 1e-9);
}

#[test]
fn bus_tail_persists_across_patterns() {
    let out = render(
        "sr=8000 ch=2 bpm=240 step=0.125s\n@echo: tail=1s\ndelay time=0.125s feedback=0.4 mix=0.5\n\n: osc pitch=C4 amp=0.2 dur=0.02s >>@echo\n\n: osc pitch=C4 amp=0.2 dur=0.02s\n",
    )
    .unwrap();
    // The delayed echo keeps ringing after the second pattern ends.
    assert!(out.samples.iter().any(|s| s.abs() > 1e-4));
}

#[test]
fn undefined_and_cyclic_buses_are_rejected() {
    let err = render("sr=8000 ch=2\n: osc >>@typo\n").unwrap_err();
    assert!(err.message.contains("undefined bus"), "{}", err.message);

    let err =
        render("sr=8000 ch=2\n@a: >>@b\ngain level=1\n\n@b: >>@a\ngain level=1\n\n: osc >>@a\n")
            .unwrap_err();
    assert!(err.message.contains("cyclic"), "{}", err.message);
}

#[test]
fn sidechain_compression_ducks_the_bass() {
    let plain = render(
        "sr=8000 ch=2 bpm=120 step=1b\n@bass:\ngain level=0.5\n\n: osc pitch=C3 amp=0.4 >>@bass\n",
    )
    .unwrap();
    let ducked = render(
        "sr=8000 ch=2 bpm=120 step=1b\n: osc pitch=C2 amp=0.5 >>@kick\n\n@bass:\n@kick >>sc\ncompress threshold=-30db ratio=8 attack=1ms release=50ms sidechain=$sc\ngain level=0.5\n\n: osc pitch=C3 amp=0.4 >>@bass\n",
    )
    .unwrap();
    let rms = |samples: &[f64]| {
        let sum: f64 = samples.iter().map(|s| s * s).sum();
        (sum / samples.len() as f64).sqrt()
    };
    assert!(rms(&ducked.samples) < rms(&plain.samples));
}

#[test]
fn follow_and_gain_duck_the_bass() {
    let plain = render(
        "sr=8000 ch=2 bpm=120 step=1b\n@bass:\ngain level=0.5\n\n: osc pitch=C3 amp=0.4 >>@bass\n",
    )
    .unwrap();
    let ducked = render(
        "sr=8000 ch=2 bpm=120 step=1b\n@bass:\n@kick\nfollow attack=1ms release=80ms >>e\ngain level=0.5-$e*0.4\n\n: osc pitch=C2 amp=0.5 >>@kick\n: osc pitch=C3 amp=0.4 >>@bass\n",
    )
    .unwrap();
    let rms = |samples: &[f64]| {
        let sum: f64 = samples.iter().map(|s| s * s).sum();
        (sum / samples.len() as f64).sqrt()
    };
    assert!(rms(&ducked.samples) < rms(&plain.samples));
}

#[test]
fn selection_keeps_deselected_feeders_for_validation() {
    // The feeder before `/` is deselected, but `@sc` is still considered
    // sent to, so the selected reader compiles.
    let out = render(
        "sr=8000 ch=2 bpm=120 step=1b\n: osc pitch=C2 amp=0.5 >>@sc\n\n/\n\n@bass:\n@sc >>s\ncompress threshold=-20db ratio=6 attack=1ms release=50ms sidechain=$s\ngain level=0.5\n\n: osc pitch=C3 amp=0.4 >>@bass\n",
    );
    assert!(out.is_ok(), "{:?}", out.err());
    // Without any feeder the read is an undefined bus.
    let err = render(
        "sr=8000 ch=2 bpm=120 step=1b\n@bass:\n@sc >>s\ncompress threshold=-20db ratio=6 attack=1ms release=50ms sidechain=$s\ngain level=0.5\n\n: osc pitch=C3 amp=0.4 >>@bass\n",
    )
    .unwrap_err();
    assert!(err.message.contains("undefined bus"), "{}", err.message);
}

#[test]
fn defined_bus_readers_see_post_processed_output() {
    // `@b` has no direct feeder and reads `@a`'s processed output; both
    // buses route to master, so the mix is 0.5*sine + 0.5*sine.
    let out = render(
        "sr=8000 ch=2 bpm=120 step=1b\n@a:\ngain level=0.5\n\n: osc pitch=C4 amp=0.4 >>@a\n\n@b:\ndrop\n@a\ngain level=1\n\n@master:\ngain level=1\n",
    )
    .unwrap();
    let reference = render("sr=8000 ch=2 bpm=120 step=1b\n: osc pitch=C4 amp=0.4\n").unwrap();
    assert_prefix_eq(&out, &reference, 1e-9);
}

#[test]
fn silent_buses_are_not_mixed_into_master() {
    // `@sc` is never defined, so it is a sidechain-only bus; its signal
    // must not reach master.
    let out = render(
        "sr=8000 ch=2 bpm=120 step=1b\n@bass:\n@sc >>s\ngain level=0.5\n\n: osc pitch=C2 amp=0.5 >>@sc\n: osc pitch=C3 amp=0.4 >>@bass\n",
    )
    .unwrap();
    let reference = render("sr=8000 ch=2 bpm=120 step=1b\n: osc pitch=C3 amp=0.2\n").unwrap();
    assert_prefix_eq(&out, &reference, 1e-9);
}

#[test]
fn buses_can_be_read_in_a_pre_bus_section() {
    let out = render(
        "sr=8000 ch=2 bpm=120 step=1b\n: osc pitch=C2 amp=0.5 >>@kick\n\nblk:\n@kick >>k\nosc pitch=$pitch\ngain level=$amp\n\n: blk pitch=C4 amp=0.2\n",
    );
    assert!(out.is_ok(), "{:?}", out.err());
}

#[test]
fn bus_block_rejects_voice_only_syntax() {
    for body in ["bus", "&x", "~e: adsr attack=0s:lin"] {
        let source = format!("sr=8000 ch=2\n@b:\n{body}\ngain level=1\n\n: osc >>@b\n");
        assert!(render(&source).is_err(), "body {body}");
    }
}

#[test]
fn send_is_rejected_before_bus() {
    let err = render("blk:\nosc\nsend to=@dub\n\n: blk\n").unwrap_err();
    assert!(err.message.contains("send"), "{}", err.message);
}

#[test]
fn bus_route_cannot_target_master() {
    let err = render("sr=8000 ch=2\n@master: >>@other\ngain level=1\n\n: osc\n").unwrap_err();
    assert!(err.message.contains("@master"), "{}", err.message);
}

#[test]
fn pre_bus_tap_cannot_satisfy_post_bus_feedback() {
    let err = render(
        "sr=8000 ch=1 bpm=120 step=0.1s\nblk:\nosc pitch=$pitch >x\ngain level=$amp\nbus\n<x\nadd\n\n: blk pitch=A4 amp=0.2\n",
    )
    .unwrap_err();
    assert!(err.message.contains("feedback '<x'"), "{}", err.message);
}

#[test]
fn pre_fader_send_keeps_tail_alive_when_main_is_muted() {
    // Delay rings out at 250 ms; `send to=@wet` sits before `gain level=0`,
    // so the main path is silent while the send tail must still reach `@wet`.
    let out = render(
        "sr=8000 ch=1 bpm=120 step=0.1s\n@wet:\ngain level=1\n\nblk:\nosc pitch=$pitch\ngain level=$amp\nbus tail=1s\ndelay type=stereo time=250ms feedback=0.5 mix=1\nsend to=@wet level=1\ngain level=0\n\n: blk pitch=A4 dur=50ms amp=0.5\n",
    )
    .unwrap();
    // Echo at 250 ms = sample 2000; second bounce at 500 ms = sample 4000.
    assert!(out.samples.len() > 4000, "len was {}", out.samples.len());
    assert!(
        out.samples[2000..2400].iter().any(|s| s.abs() > 1e-2),
        "pre-fader delayed send was cut off"
    );
    assert!(
        out.samples[4000..4400].iter().any(|s| s.abs() > 1e-2),
        "second pre-fader echo was cut off"
    );
}

#[test]
fn bus_path_preserves_logical_duration_of_short_notes() {
    // 0.5 s step with 0.1 s note through `@master:` must preserve the full
    // 0.5 s logical duration (4000 samples at 8 kHz), matching the bus-free path.
    let bus_out = render(
        "sr=8000 ch=1 bpm=120 step=1b\n@master:\ngain level=1\n\n: osc pitch=C4 dur=0.1s amp=0.4\n",
    )
    .unwrap();
    let plain = render("sr=8000 ch=1 bpm=120 step=1b\n: osc pitch=C4 dur=0.1s amp=0.4\n").unwrap();
    assert_eq!(bus_out.samples.len(), 4000);
    assert_eq!(bus_out.samples, plain.samples);
}

#[test]
fn bus_block_scalar_errors_are_eager_even_when_unused() {
    let err = render(
        "sr=8000 ch=1 bpm=120 step=0.1s\n@unused:\ngain level=1/0\n\n: osc pitch=A4 amp=0.2\n",
    )
    .unwrap_err();
    assert!(err.message.contains("division by zero"), "{}", err.message);
    assert_eq!(err.line, Some(2));
}

#[test]
fn empty_bus_before_another_bus_reports_empty_bus_definition() {
    let err =
        render("sr=8000 ch=1\n@empty:\n\n@next:\ngain level=1\n\n: osc >>@next\n").unwrap_err();
    assert_eq!(err.line, Some(2));
    assert!(
        err.message.contains("empty bus definition"),
        "{}",
        err.message
    );
}

#[test]
fn cyclic_bus_routing_reports_a_line_number() {
    let err =
        render("sr=8000 ch=1\n@a: >>@b\ngain level=1\n\n@b: >>@a\ngain level=1\n\n: osc >>@a\n")
            .unwrap_err();
    assert!(
        err.message.contains("cyclic bus routing"),
        "{}",
        err.message
    );
    assert!(err.line.is_some(), "expected a line number on cycle error");
}

// --- Extended DSP building blocks ---

fn assert_finite_nonzero(render: &Render) {
    assert!(
        render
            .samples
            .iter()
            .all(|s| s.is_finite() && s.abs() <= 1.0),
        "render left [-1, 1] or became non-finite"
    );
    assert!(
        render.samples.iter().any(|s| *s != 0.0),
        "render was silent"
    );
}

#[test]
fn extended_timbral_blocks_render() {
    let render = render(
        "bpm=120 step=1b sr=8000 ch=2\nblk:\nosc wave=saw pitch=$pitch\nfold drive=2 symmetry=0.2 mix=1\ncomb time=7ms feedback=0.4 damp=0.2 mix=0.6\nallpass time=3ms feedback=0.3 mix=0.4\nformant vowel=a shift=3 q=1.5 mix=0.7\ndcblock freq=25\ngain level=$amp\n\n: blk pitch=C4 amp=0.2\n",
    )
    .unwrap();
    assert_finite_nonzero(&render);
}

#[test]
fn extended_filter_and_eq_types_render() {
    let render = render(
        "bpm=120 step=1b sr=8000 ch=2\nblk:\nosc wave=saw pitch=$pitch\nfilter type=notch freq=900 q=2 drive=0.1\nfilter type=hp24 freq=200 q=0.7\nfilter type=ap12 freq=600\neq type=lowshelf freq=300 gain=3db q=1\neq type=highshelf freq=3000 gain=-4db q=1\ngain level=$amp\n\n: blk pitch=C4 amp=0.2\n",
    )
    .unwrap();
    assert_finite_nonzero(&render);
}

#[test]
fn colored_noise_oscillators_render() {
    for wave in ["pink", "brown"] {
        let render = render(&format!(
            "bpm=120 step=1b sr=8000 ch=1\nblk:\nosc wave={wave} pitch=$pitch\ngain level=$amp\n\n: blk pitch=C4 amp=0.2\n"
        ))
        .unwrap();
        assert_finite_nonzero(&render);
    }
}

#[test]
fn extended_space_blocks_render() {
    let render = render(
        "bpm=120 step=1b sr=8000 ch=2\n~lfo: lfo shape=sine rate=0.5\n\nblk:\nosc wave=sine pitch=$pitch\ndelay time=1/8b+~lfo*4ms feedback=0.3 mix=0.4\nallpass time=5ms feedback=0.3 mix=0.5\ndiffuse size=1 decay=0.5 mix=0.5\nreverb decay=1s size=1 predelay=10ms damp=0.4 mod=0.2 width=0.8 mix=0.5\nwidth amount=1.4 bass.mono=120\nhaas time=12ms mix=0.5\ngain level=$amp\n\n: blk pitch=C4 amp=0.2\n",
    )
    .unwrap();
    assert_finite_nonzero(&render);
}

#[test]
fn extended_dynamics_blocks_render() {
    let render = render(
        "bpm=120 step=1b sr=8000 ch=2\nblk:\nosc wave=saw pitch=$pitch\ncompress threshold=-18db ratio=4 knee=6db mix=0.8 sc.hpf=80\ntransient attack=0.3 sustain=-0.2 speed=1\ngate threshold=-40db range=-60db ratio=6 attack=2ms hold=10ms release=80ms\nlimit ceiling=-0.5db gain=3db release=40ms lookahead=2ms\nclip ceiling=-0.2db drive=2db knee=0.3\ngain level=$amp\n\n: blk pitch=C4 amp=0.2\n",
    )
    .unwrap();
    assert_finite_nonzero(&render);
}

#[test]
fn sidechain_gate_is_rhythmically_keyed() {
    // Key hits on steps 0 and 2 (0.5 s each at 120 bpm = 4000 samples); steps
    // 1 and 3 are rests so the gate closes during those halves.
    let render = render(
        "bpm=120 step=1b sr=8000 ch=1\n\
         &key: 0.0.\n\
         @gated:\n\
         @key >>sc\n\
         gate threshold=-20db range=-60db ratio=10 attack=1ms hold=1ms release=15ms sidechain=$sc\n\n\
         : osc pitch=&key dur=0.5s amp=0.8 >>@key\n\
         : osc pitch=C4 dur=2s amp=0.5 >>@gated\n",
    )
    .unwrap();
    let rms =
        |slice: &[f64]| (slice.iter().map(|s| s * s).sum::<f64>() / slice.len() as f64).sqrt();
    // Middle of step 0 (key active) vs middle of step 1 (key silent).
    let open = rms(&render.samples[1000..3000]);
    let closed = rms(&render.samples[5500..7500]);
    assert!(open > 0.2, "gate did not open during key hit: {open}");
    assert!(
        closed < open * 0.05,
        "gate did not close during rest: closed={closed}, open={open}"
    );
}

#[test]
fn lr_and_ms_split_merge_round_trip_in_place() {
    // A split immediately followed by its merge is an exact identity, so the
    // split variant matches the plain variant sample for sample.
    for pair in [("lr.split", "lr.merge"), ("ms.split", "ms.merge")] {
        let split = render(&format!(
            "bpm=120 step=1b sr=8000 ch=2\nblk:\nosc wave=saw pitch=$pitch\n{}\n{}\ngain level=$amp\n\n: blk pitch=C4 amp=0.2\n",
            pair.0, pair.1
        ))
        .unwrap();
        let plain = render(
            "bpm=120 step=1b sr=8000 ch=2\nblk:\nosc wave=saw pitch=$pitch\ngain level=$amp\n\n: blk pitch=C4 amp=0.2\n",
        )
        .unwrap();
        assert_eq!(split.samples, plain.samples, "{} round-trip", pair.0);
    }
}

#[test]
fn split_channels_can_be_processed_independently() {
    let render = render(
        "bpm=120 step=1b sr=8000 ch=2\nblk:\nosc wave=sine pitch=$pitch\nlr.split\ngain level=0.5\nswap\ngain level=0.25\nlr.merge\ngain level=$amp\n\n: blk pitch=C4 amp=0.2\n",
    )
    .unwrap();
    assert_finite_nonzero(&render);
}

#[test]
fn envelope_lifetime_survives_a_split() {
    let split = render(
        "bpm=120 step=1b sr=8000 ch=1\n~e: env decay=0.05s sustain=0 release=0.5s:lin\nblk:\nosc pitch=$pitch\nlr.split\nlr.merge\ngain level=$amp*~e\n\n: blk pitch=C4 amp=0.5\n",
    )
    .unwrap();
    let plain = render(
        "bpm=120 step=1b sr=8000 ch=1\n~e: env decay=0.05s sustain=0 release=0.5s:lin\nblk:\nosc pitch=$pitch\ngain level=$amp*~e\n\n: blk pitch=C4 amp=0.5\n",
    )
    .unwrap();
    assert_eq!(split.samples, plain.samples);
}

#[test]
fn duration_literals_in_modulated_time_parameters() {
    let delayed = render(
        "bpm=120 step=1b sr=8000 ch=2\n~lfo: lfo shape=sine rate=0.5\n\nblk:\nosc wave=sine pitch=$pitch\ndelay time=1/8b+~lfo*4ms feedback=0.2 mix=0.5\ngain level=$amp\n\n: blk pitch=C4 amp=0.2\n",
    )
    .unwrap();
    assert_finite_nonzero(&delayed);
    let widened = render(
        "bpm=120 step=1b sr=8000 ch=2\n~lfo: lfo shape=sine rate=0.5\n\nblk:\nosc wave=sine pitch=$pitch\nhaas time=12ms*~lfo mix=0.5\ngain level=$amp\n\n: blk pitch=C4 amp=0.2\n",
    )
    .unwrap();
    assert_finite_nonzero(&widened);
}

#[test]
fn duration_signal_errors_report_a_line() {
    let err =
        render("bpm=120 step=1b sr=8000 ch=2\nblk:\nosc\nfilter freq=1/0\n\n: blk\n").unwrap_err();
    assert!(err.message.contains("division by zero"), "{}", err.message);
    let err =
        render("bpm=120 step=1b sr=8000 ch=2\nblk:\nosc\ndelay time=1/0b\n\n: blk\n").unwrap_err();
    assert!(err.message.contains("division by zero"), "{}", err.message);
    let err =
        render("bpm=120 step=1b sr=8000 ch=2\nblk:\nosc\ndelay time=5x\n\n: blk\n").unwrap_err();
    assert!(
        err.message.contains("invalid duration unit"),
        "{}",
        err.message
    );
}

#[test]
fn comb_source_errors_are_reported() {
    let err = render("bpm=120 step=1b sr=8000\nblk:\nosc\ncomb pitch=C4 freq=440\n\n: blk\n")
        .unwrap_err();
    assert!(err.message.contains("at most one"), "{}", err.message);
    let err =
        render("bpm=120 step=1b sr=8000\nblk:\nosc\ncomb time=5ms max=1ms\n\n: blk\n").unwrap_err();
    assert!(err.message.contains("exceeds 'max'"), "{}", err.message);
    let err = render("bpm=120 step=1b sr=8000 ch=2\nblk:\nosc\nbus\ncomb\n\n: blk\n").unwrap_err();
    assert!(err.message.contains("after bus"), "{}", err.message);
}

#[test]
fn allpass_and_delay_max_validation() {
    let err = render("bpm=120 step=1b sr=8000\nblk:\nosc\nallpass time=10ms max=1ms\n\n: blk\n")
        .unwrap_err();
    assert!(
        err.message.contains("'max' must be at least 'time'"),
        "{}",
        err.message
    );
    let err = render("bpm=120 step=1b sr=8000\nblk:\nosc\ndelay time=1s max=10ms\n\n: blk\n")
        .unwrap_err();
    assert!(
        err.message.contains("'max' must be at least 'time'"),
        "{}",
        err.message
    );
}

#[test]
fn unknown_extension_types_are_reported() {
    for (params, expected) in [
        ("filter type=bogus freq=500", "unknown filter type"),
        ("eq type=bogus freq=500", "unknown eq type"),
        ("osc wave=bogus", "unknown oscillator wave"),
    ] {
        let err = render(&format!(
            "bpm=120 step=1b sr=8000\nblk:\nosc\n{params}\n\n: blk\n"
        ))
        .unwrap_err();
        assert!(
            err.message.contains(expected),
            "{}: {}",
            params,
            err.message
        );
    }
}

#[test]
fn split_words_accept_no_parameters() {
    for word in ["lr.split", "lr.merge", "ms.split", "ms.merge"] {
        let err = render(&format!(
            "bpm=120 step=1b sr=8000\nblk:\nosc\nosc\n{word} x=1\n\n: blk\n"
        ))
        .unwrap_err();
        assert!(
            err.message.contains("unknown parameter"),
            "{}: {}",
            word,
            err.message
        );
    }
}

#[test]
fn post_bus_new_blocks_flush_their_tails() {
    let render = render(
        "bpm=120 step=1b sr=8000 ch=1\nblk:\nosc wave=sine pitch=$pitch\ngain level=$amp\nbus tail=2s\nreverb decay=0.5s size=1 mix=1\nallpass time=10ms feedback=0.5 mix=1\ncomb time=8ms feedback=0.5 damp=0.2 mix=1\ndiffuse size=1 decay=0.5 mix=1\nlimit lookahead=2ms\nhaas time=5ms mix=1\n\n: blk pitch=C4 dur=50ms amp=0.5\n",
    )
    .unwrap();
    // The 50 ms pluck ends at sample 400; the reverb/allpass/comb tails must
    // ring well past it and terminate before the 2 s ceiling.
    assert!(render.samples.len() > 400, "len {}", render.samples.len());
    assert!(
        render.samples.len() < 16_000,
        "len {}",
        render.samples.len()
    );
    assert!(render.samples[400..].iter().any(|s| s.abs() > 1e-4));
}

#[test]
fn extended_blocks_are_panic_free_at_low_sample_rate() {
    let render = render(
        "bpm=120 step=1b sr=8 ch=1\nblk:\nosc\nfold\ncomb time=1ms feedback=0.3 damp=0.2\nallpass time=1ms feedback=0.3\nformant vowel=a shift=12 q=4\ndcblock freq=1\nfilter type=notch freq=1\ngain level=$amp\nbus tail=1s\nreverb decay=1s size=0.25 predelay=0s mix=0.5\ndiffuse size=0.1 decay=0.5\nlimit lookahead=2ms\nclip\ngate\ncompress knee=6db mix=0.5 sc.hpf=0\n\n: blk pitch=C4 amp=0.2\n",
    )
    .unwrap();
    assert!(render.samples.iter().all(|s| s.is_finite()));
}

#[test]
fn reverb_works_at_eight_kilohertz() {
    let render = render(
        "bpm=120 step=1b sr=8000 ch=2\nblk:\nosc wave=sine pitch=$pitch\ngain level=$amp\nbus tail=2s\nreverb decay=1s size=1 predelay=0s damp=0.4 mod=0.2 width=1 mix=1\n\n: blk pitch=C4 dur=50ms amp=0.5\n",
    )
    .unwrap();
    assert!(render
        .samples
        .iter()
        .all(|s| s.is_finite() && s.abs() <= 1.0));
    assert!(render.samples.iter().any(|s| *s != 0.0));
}

#[test]
fn modulated_duration_parameters_accept_taps_and_signals() {
    // A pre-bus tap may modulate `delay time`, and `formant vowel=$tap` falls
    // back to the signal path for anything that is not a literal vowel.
    let render = render(
        "bpm=120 step=1b sr=8000 ch=2\nblk:\nosc wave=sine pitch=$pitch >x\ndelay time=5ms+$x*2ms feedback=0.2 mix=0.5\nfold drive=1.5+$x*0.5\nformant vowel=$x shift=0 q=1\nslew rise=1ms fall=1ms\ngain level=$amp\n\n: blk pitch=C4 amp=0.2\n",
    );
    assert!(render.is_ok(), "{:?}", render.err());
    let render = render.unwrap();
    assert!(render
        .samples
        .iter()
        .all(|s| s.is_finite() && s.abs() <= 1.0));
}

#[test]
fn post_bus_duration_signals_reject_voice_syntax() {
    let err = render(
        "bpm=120 step=1b sr=8000 ch=2\n~e: env decay=0.1s\nblk:\nosc\nbus\ndelay time=~e*1ms\n\n: blk\n",
    )
    .unwrap_err();
    assert!(
        err.message.contains("not allowed after bus"),
        "{}",
        err.message
    );
    let err =
        render("bpm=120 step=1b sr=8000 ch=2\nblk:\nosc\nbus\nreverb decay=$pitch\n\n: blk\n")
            .unwrap_err();
    assert!(
        err.message.contains("not allowed after bus"),
        "{}",
        err.message
    );
}

#[test]
fn formant_accepts_literal_and_modulated_vowels() {
    for vowel in ["a", "e", "i", "o", "u"] {
        let render = render(&format!(
            "bpm=120 step=1b sr=8000 ch=1\nblk:\nosc wave=saw pitch=$pitch\nformant vowel={vowel} shift=2 q=1.2\ngain level=$amp\n\n: blk pitch=C4 amp=0.2\n"
        ))
        .unwrap();
        assert!(render.samples.iter().any(|s| *s != 0.0), "vowel {vowel}");
    }
}

#[test]
fn modulated_allpass_reverb_and_delay_with_spread_clamp_cleanly() {
    // Negative LFO excursions on `allpass time` and `reverb decay` must clamp
    // smoothly rather than aborting, and dynamic `delay` with `spread` must
    // allocate enough buffer for `max + |spread|`.
    let out = render(
        "bpm=120 step=1b sr=8000 ch=2\n\
         ~lfo: lfo shape=sine rate=2\n\
         blk:\n\
         osc wave=sine pitch=$pitch\n\
         allpass time=2ms+~lfo*5ms feedback=0.3 mix=0.5\n\
         delay time=5ms+~lfo*2ms max=10ms spread=10ms feedback=0.2 mix=0.5\n\
         reverb decay=0.1s+~lfo*0.5s size=0.5 mix=0.4\n\
         gain level=$amp\n\n\
         : blk pitch=C4 amp=0.2\n",
    )
    .unwrap();
    assert_finite_nonzero(&out);
}

// --- Inline commands, pipes, `osc amp=`, and bare `gain` -------------------

#[test]
fn inline_single_stage_and_piped_commands_render() {
    let single = render_ok("bpm=120 step=1b sr=8000\n: osc pitch=C4 amp=0.3\n");
    let piped =
        render_ok("bpm=120 step=1b sr=8000\n: osc pitch=C4 amp=0.3 | filter freq=1200 | gain\n");
    assert!(single.samples.iter().any(|s| *s != 0.0));
    assert!(piped.samples.iter().any(|s| *s != 0.0));
    assert_eq!(single.samples.len(), piped.samples.len());
    // A single-stage `lfo` command feeds an inline effect.
    let lfo = render_ok("bpm=120 step=1b sr=8000\n: lfo shape=sine rate=2 | gain level=0.2\n");
    assert!(lfo.samples.iter().all(|s| s.is_finite() && s.abs() <= 1.0));
}

#[test]
fn piped_blocks_match_their_multiline_forms() {
    let piped = render_ok(
        "bpm=120 step=1b sr=8000\nblk:\nosc wave=saw pitch=$pitch | filter freq=800 q=1.2 | gain\n\n: blk pitch=C4 amp=0.4\n",
    );
    let multiline = render_ok(
        "bpm=120 step=1b sr=8000\nblk:\nosc wave=saw pitch=$pitch\nfilter freq=800 q=1.2\ngain\n\n: blk pitch=C4 amp=0.4\n",
    );
    assert_eq!(piped.samples, multiline.samples);

    let bus_piped = render_ok(
        "bpm=120 step=1b sr=8000 ch=2\nblk:\nosc wave=saw pitch=$pitch | gain | bus tail=0.2s | pan pos=0.2 | gain level=0.6\n\n: blk pitch=C4 amp=0.3\n",
    );
    let bus_multiline = render_ok(
        "bpm=120 step=1b sr=8000 ch=2\nblk:\nosc wave=saw pitch=$pitch\ngain\nbus tail=0.2s\npan pos=0.2\ngain level=0.6\n\n: blk pitch=C4 amp=0.3\n",
    );
    assert_eq!(bus_piped.samples, bus_multiline.samples);

    let verb_piped = render_ok(
        "bpm=120 step=1b sr=8000 ch=2\n@verb:\nreverb decay=1s mix=0.4 | gain level=0.6\n\n: osc pitch=C4 amp=0.3 >>@verb\n",
    );
    let verb_multiline = render_ok(
        "bpm=120 step=1b sr=8000 ch=2\n@verb:\nreverb decay=1s mix=0.4\ngain level=0.6\n\n: osc pitch=C4 amp=0.3 >>@verb\n",
    );
    assert_eq!(verb_piped.samples, verb_multiline.samples);

    // Feedback and bus reads work across pipes, matching the multi-line form.
    let fb_piped = render_ok(
        "bpm=120 step=1b sr=8000\nblk:\nosc wave=saw pitch=$pitch >x | <x | sub | gain\n\n: blk pitch=C4 amp=0.4\n",
    );
    let fb_multiline = render_ok(
        "bpm=120 step=1b sr=8000\nblk:\nosc wave=saw pitch=$pitch >x\n<x\nsub\ngain\n\n: blk pitch=C4 amp=0.4\n",
    );
    assert_eq!(fb_piped.samples, fb_multiline.samples);

    let read_piped = render_ok(
        "bpm=120 step=1b sr=8000\n@verb:\ngain level=0.4\n\nblk:\n@verb | osc pitch=$pitch fm=0.2 | gain\n\n: blk pitch=C4 amp=0.3\n",
    );
    let read_multiline = render_ok(
        "bpm=120 step=1b sr=8000\n@verb:\ngain level=0.4\n\nblk:\n@verb\nosc pitch=$pitch fm=0.2\ngain\n\n: blk pitch=C4 amp=0.3\n",
    );
    assert_eq!(read_piped.samples, read_multiline.samples);
}

#[test]
fn osc_amp_scales_output_and_defaults_to_unity() {
    let unity = render_ok("bpm=120 step=1b sr=8000\n: osc pitch=C4\n");
    let explicit = render_ok("bpm=120 step=1b sr=8000\n: osc pitch=C4 amp=1\n");
    let scaled = render_ok("bpm=120 step=1b sr=8000\n: osc pitch=C4 amp=0.25\n");
    assert_eq!(unity.samples, explicit.samples);
    for (s, u) in scaled.samples.iter().zip(unity.samples.iter()) {
        assert!((s * 4.0 - u).abs() < 1e-12, "{s} vs {u}");
    }
}

#[test]
fn osc_amp_envelope_extends_voice_lifetime() {
    let gated = render_ok(
        "bpm=120 step=1b sr=8000\n~e: adsr attack=0s:lin decay=0s:lin sustain=1 release=0.5s:lin\n: osc pitch=C4 amp=~e\n",
    );
    assert_eq!(gated.samples.len(), 8000);
    // A one-shot tail outlives the 0.5 s gate.
    let one_shot = render_ok("bpm=120 step=1b sr=8000\n~e: env decay=1s\n: osc pitch=C4 amp=~e\n");
    assert_eq!(one_shot.samples.len(), 8000);
}

#[test]
fn osc_amp_and_gain_level_share_one_amp_slot_interpretation() {
    let osc_amp = render_ok("bpm=120 step=1b sr=8\n&v: 4z.0\n: osc pitch=C4 amp=&v\n");
    let explicit_gain =
        render_ok("bpm=120 step=1b sr=8\n&v: 4z.0\n: osc pitch=C4 | gain level=&v\n");
    let bare_gain = render_ok("bpm=120 step=1b sr=8\n&v: 4z.0\n: amp=&v | osc pitch=C4 | gain\n");
    assert_eq!(osc_amp.samples, explicit_gain.samples);
    assert_eq!(osc_amp.samples, bare_gain.samples);

    // The same slot resolves as `SeqKind::Amp` (`z` -> 1.0) in `osc amp=` and
    // `SeqKind::Numeric` (`z` -> 35.0) in `filter freq=`.
    let mixed = render_ok(
        "bpm=120 step=1b sr=8000\n&v: z\n: osc wave=saw pitch=C4 amp=&v*0.5 | filter freq=200+&v*40\n",
    );
    let expected =
        render_ok("bpm=120 step=1b sr=8000\n: osc wave=saw pitch=C4 amp=0.5 | filter freq=1600\n");
    assert_eq!(mixed.samples, expected.samples);

    // Amp slots also resolve inside slide targets.
    let slid = render_ok(
        "bpm=120 step=1b sr=8000\n~dep: slide dur=0.1s:lin\n&v: 4z\n: osc pitch=C4 amp=~dep>(&v*0.32)\n",
    );
    assert!(slid.samples.iter().all(|s| s.is_finite() && s.abs() <= 1.0));
}

#[test]
fn osc_freq_matches_the_equivalent_pitch() {
    // A4 is exactly 440 Hz, so `freq=440` and `pitch=A4` are identical.
    let freq = render_ok("bpm=120 step=1b sr=8000\n: osc wave=saw freq=440 amp=0.4\n");
    let pitch = render_ok("bpm=120 step=1b sr=8000\n: osc wave=saw pitch=A4 amp=0.4\n");
    assert_eq!(freq.samples, pitch.samples);
}

#[test]
fn osc_freq_and_detune_compose_and_work_after_bus() {
    let freq = render_ok("bpm=120 step=1b sr=8000\n: osc wave=saw freq=440 detune=0.5 amp=0.4\n");
    let pitch = render_ok("bpm=120 step=1b sr=8000\n: osc wave=saw pitch=A4 detune=0.5 amp=0.4\n");
    assert_eq!(freq.samples, pitch.samples);

    // A `freq` oscillator needs no voice pitch, so it works post-bus.
    let post = render_ok(
        "bpm=120 step=1b sr=8000 ch=2\nblk:\nosc freq=220 amp=0.3\nbus\nosc freq=330 amp=0.2\nadd\n\n: blk\n",
    );
    assert!(!post.samples.is_empty());

    // `sync.freq` drives hard sync without a voice pitch.
    let synced = render_ok(
        "bpm=120 step=1b sr=8000\n: osc wave=saw freq=220 sync=1 sync.freq=880 amp=0.4\n",
    );
    assert!(!synced.samples.is_empty());
}

#[test]
fn osc_freq_conflicts_are_reported() {
    for source in [
        "bpm=120 step=1b sr=8000\n: osc freq=440 pitch=C4\n",
        "bpm=120 step=1b sr=8000\n: osc freq=440 degree=0\n",
        "bpm=120 step=1b sr=8000\n: osc freq=440 sync.pitch=C4 sync.freq=880\n",
        "bpm=120 step=1b sr=8000\nblk:\nosc freq=440 pitch=C4\n\n: blk\n",
        "bpm=120 step=1b sr=8000\nblk:\nosc freq=440 sync.freq=880 sync.pitch=C4\n\n: blk\n",
    ] {
        assert!(render(source).is_err(), "{source}");
    }
}

#[test]
fn osc_pitch_and_amp_work_after_bus() {
    // `osc pitch=C4` needs no `sync.pitch` when `sync` is omitted.
    let ok = render(
        "bpm=120 step=1b sr=8000 ch=2\nblk:\nosc\ngain\nbus\nosc pitch=C4 amp=0.3\nadd\n\n: blk amp=0.5\n",
    );
    assert!(ok.is_ok(), "{:?}", ok.err());
    let inline = render(
        "bpm=120 step=1b sr=8000 ch=2\n: osc pitch=C4 | bus | osc pitch=C4 amp=0.3 | add | gain level=0.5\n",
    );
    assert!(inline.is_ok(), "{:?}", inline.err());
    // The same holds inside a `@NAME:` bus body after its depth-1 input.
    let bus_block = render(
        "bpm=120 step=1b sr=8000 ch=2\n@verb:\nosc pitch=C4 amp=0.3\ndrop\n\n: osc pitch=C4 amp=0.4 >>@verb\n",
    );
    assert!(bus_block.is_ok(), "{:?}", bus_block.err());

    let err =
        render("bpm=120 step=1b sr=8000 ch=2\nblk:\nosc\nbus\nosc pitch=C4 sync=1\nadd\n\n: blk\n")
            .unwrap_err();
    assert!(
        err.message.contains("sync.pitch is required after bus"),
        "{}",
        err.message
    );
    for amp in ["~env", "$amp"] {
        let err = render(&format!(
            "bpm=120 step=1b sr=8000 ch=2\n~env: env decay=0.1s\nblk:\nosc\nbus\nosc pitch=C4 amp={amp}\nadd\n\n: blk\n"
        ))
        .unwrap_err();
        assert!(
            err.message.contains("not allowed after bus"),
            "{amp}: {}",
            err.message
        );
    }
}

#[test]
fn bare_gain_defaults_to_the_voice_amp_track() {
    let piped = render_ok("bpm=120 step=1b sr=8000\n: amp=0.4 | osc pitch=C4 | gain\n");
    let explicit = render_ok("bpm=120 step=1b sr=8000\n: osc pitch=C4 amp=0.4\n");
    assert_eq!(piped.samples, explicit.samples);

    // A block-local `amp=` assignment does not override bare `gain`.
    let block = render_ok(
        "bpm=120 step=1b sr=8000\nblk:\namp=0.2\nosc pitch=$pitch\ngain\n\n: blk pitch=C4 amp=0.4\n",
    );
    assert_eq!(block.samples, explicit.samples);
    // Explicit `gain level=$amp` does observe the block-local binding.
    let local = render_ok(
        "bpm=120 step=1b sr=8000\nblk:\namp=0.2\nosc pitch=$pitch\ngain level=$amp\n\n: blk pitch=C4 amp=0.4\n",
    );
    let local_expected = render_ok("bpm=120 step=1b sr=8000\n: osc pitch=C4 amp=0.2\n");
    assert_eq!(local.samples, local_expected.samples);
}

#[test]
fn a_bare_gain_envelope_extends_the_voice_and_is_unity_after_bus() {
    let enveloped = render_ok(
        "bpm=120 step=1b sr=8000\n~e: adsr attack=0s:lin decay=0s:lin sustain=1 release=0.5s:lin\n: amp=~e | osc pitch=C4 | gain\n",
    );
    assert_eq!(enveloped.samples.len(), 8000);

    let with = render(
        "bpm=120 step=1b sr=8000 ch=2\nblk:\nosc wave=saw pitch=$pitch\ngain\nbus\ngain\n\n: blk pitch=C4 amp=0.3\n",
    )
    .unwrap();
    let without = render(
        "bpm=120 step=1b sr=8000 ch=2\nblk:\nosc wave=saw pitch=$pitch\ngain\nbus\n\n: blk pitch=C4 amp=0.3\n",
    )
    .unwrap();
    assert_eq!(with.samples, without.samples);
}

#[test]
fn osc_amp_and_bare_gain_compose_explicitly() {
    let both =
        render_ok("bpm=120 step=1b sr=8000\namp=0.5\n: osc wave=saw pitch=C4 amp=0.3 | gain\n");
    let expected = render_ok("bpm=120 step=1b sr=8000\n: osc wave=saw pitch=C4 amp=0.15\n");
    assert_eq!(both.samples, expected.samples);
}

#[test]
fn inline_pipes_support_assignments_taps_feedback_and_bus_reads() {
    let score = render(
        "bpm=120 step=1b sr=8000 ch=2\n\
         ~pluck: env decay=0.2s\n\
         @verb:\n\
         gain level=0.5\n\n\
         : base=D4 offset=7 pitch=$base+$offset amp=~pluck*0.3 | osc | gain\n\n\
         : cutoff=700 bright=1400 amp=~pluck*0.2 degree=1 | osc wave=saw | filter freq=$cutoff+~pluck*$bright | gain\n\n\
         : pitch=C4 | osc wave=saw pitch=$pitch+12 | gain\n\n\
         : osc pitch=C4 >x | $x | add | gain level=0.2\n\n\
         : <fb | osc pitch=E4 fm=0.1 >fb | gain level=0.2\n\n\
         : @verb | osc pitch=G4 fm=0.3 | gain level=0.2\n\n\
         : osc pitch=C4 | gain >x >>@verb\n",
    );
    assert!(score.is_ok(), "{:?}", score.err());
    let score = score.unwrap();
    assert!(score
        .samples
        .iter()
        .all(|s| s.is_finite() && s.abs() <= 1.0));
    assert!(score.samples.iter().any(|s| *s != 0.0));
}

#[test]
fn inline_bus_chains_support_unison_send_effects_and_tails() {
    let render = render(
        "bpm=120 step=1b sr=8000 ch=2\n\
         @dub: tail=0.5s\n\
         delay time=50ms feedback=0.4 mix=0.5\n\
         gain level=0.5\n\n\
         : osc pitch=C4 amp=0.3 | bus unison=2 detune=0.1 spread=0.6 tail=0.5s | filter freq=1200 | send to=@dub level=0.2 | gain level=0.8\n",
    );
    assert!(render.is_ok(), "{:?}", render.err());
    let render = render.unwrap();
    assert!(render
        .samples
        .iter()
        .all(|s| s.is_finite() && s.abs() <= 1.0));
    // The 0.5 s step (4000 samples) rings out through the delay tail.
    assert!(render.samples.len() > 4500, "len {}", render.samples.len());
}

#[test]
fn named_blocks_can_be_piped_into_inline_effects() {
    let piped = render_ok(
        "bpm=120 step=1b sr=8000\nlead:\nosc wave=saw pitch=$pitch | filter freq=900 | gain\n\n: lead degree=1 amp=0.3 | reverb mix=0.4\n",
    );
    let inline = render_ok(
        "bpm=120 step=1b sr=8000\n: osc wave=saw degree=1 amp=0.3 | filter freq=900 | gain | reverb mix=0.4\n",
    );
    assert_eq!(piped.samples.len(), inline.samples.len());
    for (a, b) in piped.samples.iter().zip(inline.samples.iter()) {
        assert!((a - b).abs() < 1e-12, "{a} vs {b}");
    }
}

#[test]
fn inline_commands_honor_slot_prefixes() {
    let prefixed = render_ok(
        "bpm=120 step=1b sr=8000\n&A_0: 04\n&A_vel: 4z\n:A_ osc wave=saw pitch=C4+&0 amp=&vel | filter freq=800\n",
    );
    let plain = render_ok(
        "bpm=120 step=1b sr=8000\n&0: 04\n&vel: 4z\n: osc wave=saw pitch=C4+&0 amp=&vel | filter freq=800\n",
    );
    assert_eq!(prefixed.samples, plain.samples);
}

#[test]
fn inline_command_errors_are_reported_with_lines() {
    let cases = [
        (
            "bpm=120\n: filter freq=800\n",
            "stack underflow in 'filter'",
            2,
        ),
        ("bpm=120\n: osc | add\n", "stack underflow in 'add'", 2),
        (
            "bpm=120\n: osc | osc\n",
            "a voice block must leave exactly one signal on the stack",
            2,
        ),
        (
            "bpm=120\n: osc >>x\n",
            "a voice block must leave exactly one signal on the stack",
            2,
        ),
        (
            "bpm=120\nbs:\nosc\nbus\ngain\n\n: bs | reverb\n",
            "block 'bs' contains 'bus' and cannot be called from a block",
            7,
        ),
        (
            "bpm=120\n: osc | bus | bus\n",
            "a block may contain only one 'bus'",
            2,
        ),
        (
            "bpm=120\n: osc | bus | filter track=1\n",
            "filter track is not allowed after bus",
            2,
        ),
        (
            "bpm=120\n: osc | bus | gain level=$amp\n",
            "not allowed after bus",
            2,
        ),
        (
            "bpm=120\n@v:\ngain\n\n: osc | send to=@v\n",
            "'send' is only allowed after bus",
            5,
        ),
        (
            "bpm=120\n: sr=44100 | osc\n",
            "'sr' can only be bound globally",
            2,
        ),
        (
            "bpm=120\n: osc sr=44100\n",
            "'sr' can only be bound globally",
            2,
        ),
        (
            "bpm=120\n: amp=0.2 amp=0.3 | osc | gain\n",
            "duplicate parameter 'amp'",
            2,
        ),
        (
            "bpm=120\n: osc wave=saw wave=tri\n",
            "duplicate parameter 'wave'",
            2,
        ),
        ("bpm=120\n: osc bogus=1\n", "unknown parameter 'bogus'", 2),
        ("bpm=120\n: osc | >>@verb\n", "empty pipe segment", 2),
        (
            "bpm=120\n: osc >>@verb | filter\n",
            "bus routing must appear at the end of an inline command",
            2,
        ),
        ("bpm=120\n: osc |\n", "empty pipe segment", 2),
        ("bpm=120\n: | osc\n", "empty pipe segment", 2),
        ("bpm=120\n: osc | | filter\n", "empty pipe segment", 2),
    ];
    for (source, message, expected_line) in cases {
        let err = render(source).unwrap_err();
        assert!(
            err.message.contains(message),
            "source {source:?}: {}",
            err.message
        );
        assert_eq!(err.line, Some(expected_line), "source {source:?}");
    }
}

// --- Unified duration parsing ---

#[test]
fn unified_durations_work_for_step_and_dur() {
    for source in [
        "bpm=120 step=1/8b sr=8000\n: osc pitch=C4 amp=0.5\n",
        "bpm=120 step=(1+2)/4b sr=8000\n: osc pitch=C4 amp=0.5\n",
        "bpm=120 step=1b sr=8000\n: osc pitch=C4 dur=3/16b amp=0.5\n",
        "bpm=120 step=1b sr=8000\n&d: 12\n: osc pitch=C4 dur=1/8b*&d amp=0.5\n",
        "bpm=120 step=1b sr=8000\n: osc pitch=C4 dur=(1s/1b)*1/4b amp=0.5\n",
    ] {
        let render = render(source).unwrap_or_else(|e| panic!("{source:?}: {e}"));
        assert!(render.samples.iter().any(|s| *s != 0.0), "{source:?}");
    }
}

#[test]
fn unified_durations_work_for_env_and_slide() {
    let env = render(
        "bpm=120 step=1b sr=8000 ch=1\n~e: env attack=1/16b:exp hold=1/8b decay=3/8b:exp sustain=0.5 release=(1+1)/4b:lin\n: osc pitch=C4 amp=~e\n",
    )
    .unwrap();
    assert!(env.samples.iter().any(|s| *s != 0.0));
    let slide =
        render("bpm=120 step=1b sr=8000 ch=1\n~s: slide dur=1/8b:exp\n: osc pitch=~s<C4 amp=0.5\n")
            .unwrap();
    assert!(slide.samples.iter().any(|s| *s != 0.0));
}

#[test]
fn unified_durations_work_for_lfo_period_and_bus_tail() {
    let lfo = render(
        "bpm=120 step=1b sr=8\n~l: lfo shape=sine period=1/4b+1/8b sync=free\n: osc amp=0.5 transpose=~l\n",
    )
    .unwrap();
    assert!(lfo.samples.iter().all(|s| s.is_finite()));
    let bus = render(
        "bpm=120 step=1b sr=8000 ch=1\nblk:\nosc wave=sine pitch=$pitch\ngain level=$amp\nbus tail=1/2b+250ms\nreverb decay=0.4s size=1 mix=1\n\n: blk pitch=C4 dur=50ms amp=0.5\n",
    )
    .unwrap();
    assert!(bus.samples.len() > 400, "len {}", bus.samples.len());
}

#[test]
fn unified_durations_work_for_mix_strip_tail() {
    let render = render(
        "bpm=120 step=1b sr=8000 ch=2\n@verb: tail=(1+1)/2s\ndelay time=50ms feedback=0.4 mix=1\n\n: osc pitch=C4 amp=0.2 dur=0.02s >>@verb\n",
    )
    .unwrap();
    assert!(render.samples.iter().any(|s| *s != 0.0));
}

#[test]
fn delay_time_expression_fraction_constant_folds() {
    let source = |delay: &str| {
        format!(
            "bpm=120 step=1b sr=8000 ch=1\nblk:\nosc wave=sine pitch=$pitch\ngain level=$amp\ndelay {delay} feedback=0.3 mix=0.5\n\n: blk pitch=C4 dur=50ms amp=0.5\n"
        )
    };
    let folded = render(&source("time=(1+2)/4b")).unwrap();
    let literal = render(&source("time=0.75b")).unwrap();
    assert_eq!(folded.samples, literal.samples);
    // At 120 BPM `(1+2)/4b` is `0.75b` = 375 ms, so a 100 ms ceiling must fail
    // exactly like the literal, proving the expression folded to a constant and
    // selected the static delay path.
    for delay in ["time=(1+2)/4b max=100ms", "time=0.75b max=100ms"] {
        let err = render(&source(delay)).unwrap_err();
        assert!(
            err.message.contains("'max' must be at least 'time'"),
            "{delay}: {}",
            err.message
        );
    }
}

#[test]
fn modulated_duration_accepts_unified_forms() {
    let render = render(
        "bpm=120 step=1b sr=8000 ch=2\n~lfo: lfo shape=sine rate=1\nblk:\nosc wave=sine pitch=$pitch\ndelay time=(1+2)/4b+~lfo*4ms feedback=0.3 mix=0.5\ngain level=$amp\n\n: blk pitch=C4 amp=0.2\n",
    )
    .unwrap();
    assert!(render.samples.iter().all(|s| s.is_finite()));
    assert!(render.samples.iter().any(|s| *s != 0.0));
}

#[test]
fn unified_duration_rejections_are_reported() {
    let cases = [
        (
            "bpm=120 step=1/(4b)\n: osc pitch=C4 amp=0.5\n",
            "number cannot be divided by a duration",
        ),
        (
            "bpm=120 step=1/2/4b\n: osc pitch=C4 amp=0.5\n",
            "number cannot be divided by a duration",
        ),
        (
            "bpm=120 step=1s/1b\n: osc pitch=C4 amp=0.5\n",
            "'b', 's', or 'ms' unit",
        ),
        (
            "bpm=120 step=1b\n: osc pitch=C4 dur=1+1/2b amp=0.5\n",
            "cannot mix a duration and a number",
        ),
        (
            "bpm=120 step=1b\n~l: lfo shape=sine period=1+1/2b\n: osc pitch=C4 amp=0.5 transpose=~l\n",
            "cannot mix a duration and a number",
        ),
        (
            "bpm=120 step=1b sr=8000 ch=2\nblk:\nosc\ndelay time=1/2/4b\n\n: blk\n",
            "number cannot be divided by a duration",
        ),
        (
            "bpm=120 step=1b sr=8000 ch=2\nblk:\nosc\ndelay time=1b*1b\n\n: blk\n",
            "cannot be multiplied by a duration",
        ),
    ];
    for (source, message) in cases {
        let err = render(source).unwrap_err();
        assert!(err.message.contains(message), "{source:?}: {}", err.message);
    }
}

// --- Modulatable `degree` and fractional scale degrees ---

/// A block that pushes the voice pitch track and scales it by `0.01`, so the
/// rendered mono samples equal the selected MIDI value divided by 100.
const PROBE_BLOCK: &str = "probe:\n$pitch\ngain level=0.01\n\n";

fn assert_close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < 1e-9,
        "expected {expected}, got {actual}"
    );
}

#[test]
fn fractional_scalar_degree_matches_explicit_pitch() {
    // Fractional degrees interpolate between adjacent scale notes: 0.5 in
    // C major is the midpoint of C4 (60) and D4 (62), i.e. MIDI 61.
    for (degree, pitch) in [("0.5", "61"), ("2.5", "64.5"), ("-0.5", "59.5")] {
        let by_degree = render_ok(&format!(
            "bpm=120 step=1b sr=8000\n: osc degree={degree} amp=0.5\n"
        ));
        let by_pitch = render_ok(&format!(
            "bpm=120 step=1b sr=8000\n: osc pitch={pitch} amp=0.5\n"
        ));
        assert_eq!(by_degree.samples, by_pitch.samples, "degree={degree}");
    }
}

#[test]
fn fractional_degree_renders_smooth_audio() {
    // A fractional tie-group degree still renders finite, non-zero audio.
    let render = render_ok("bpm=120 step=1b sr=8000\n&0: 0123\n: osc degree=&0+0.5 amp=0.5\n");
    assert!(render.samples.iter().any(|&s| s != 0.0));
    assert!(render.samples.iter().all(|s| s.is_finite()));
}

#[test]
fn tied_slot_degree_folds_to_exact_midi() {
    // `degree=&0+7` with `&0: 02` picks degrees 7 and 9; the tie keeps them in
    // one voice, so the probe reads C5 (72) then E5 (76).
    let render = render_ok(&format!(
        "bpm=120 step=1s sr=1000\n{PROBE_BLOCK}&0: 02\n&t: 01\n: probe degree=&0+7 tie=&t\n"
    ));
    assert_eq!(render.samples.len(), 2000);
    assert_close(render.samples[0], 0.72);
    assert_close(render.samples[999], 0.72);
    assert_close(render.samples[1000], 0.76);
    assert_close(render.samples[1999], 0.76);
}

#[test]
fn arriving_slide_interpolates_in_degree_space() {
    // An arriving slide from degree 0 to degree 4 (C4 -> G4) over 0.5 s. Half
    // way through the slide the degree is exactly 2.0, so the MIDI value is
    // E4 (64), not the MIDI-space midpoint 63.5.
    let render = render_ok(&format!(
        "bpm=120 step=1s sr=1000\n~glide: slide dur=0.5s:lin\n{PROBE_BLOCK}&0: 04\n&t: 01\n: probe degree=~glide<&0 tie=&t\n"
    ));
    assert_eq!(render.samples.len(), 2000);
    assert_close(render.samples[0], 0.60);
    assert_close(render.samples[499], 0.60);
    assert_close(render.samples[750], 0.64);
    assert_close(render.samples[1000], 0.67);
    assert_close(render.samples[1999], 0.67);
}

#[test]
fn departing_slide_interpolates_in_degree_space() {
    // A departing slide starts at the tied onset (1 s) and reaches degree 4
    // 0.5 s later.
    let render = render_ok(&format!(
        "bpm=120 step=1s sr=1000\n~glide: slide dur=0.5s:lin\n{PROBE_BLOCK}&0: 04\n&t: 01\n: probe degree=~glide>&0 tie=&t\n"
    ));
    assert_eq!(render.samples.len(), 2000);
    assert_close(render.samples[0], 0.60);
    assert_close(render.samples[999], 0.60);
    assert_close(render.samples[1250], 0.64);
    assert_close(render.samples[1500], 0.67);
    assert_close(render.samples[1999], 0.67);
}

#[test]
fn degree_slide_that_does_not_fit_is_rejected() {
    // The arriving slide is longer than the step before the tied onset.
    let arriving = render(&format!(
        "bpm=120 step=1s sr=1000\n~glide: slide dur=2s:lin\n{PROBE_BLOCK}&0: 04\n&t: 01\n: probe degree=~glide<&0 tie=&t\n"
    ));
    assert!(arriving.is_err());
    // A departing slide crosses the next onset (or the gate) when it is longer
    // than the step.
    let departing = render(&format!(
        "bpm=120 step=1s sr=1000\n~glide: slide dur=2s:lin\n{PROBE_BLOCK}&0: 044\n&t: 011\n: probe degree=~glide>&0 tie=&t\n"
    ));
    assert!(departing.is_err());
}

#[test]
fn degree_envelope_does_not_extend_voice_lifetime() {
    // The pitch envelope sweeps an octave but the voice still ends at the
    // 0.5 s gate because `amp` has no envelope.
    let render = render_ok(
        "bpm=120 step=1b sr=8\n~env: adsr attack=0.1s:lin decay=0s:lin sustain=1 release=0.5s:lin\n: osc degree=0+~env*7 amp=0.5\n",
    );
    assert_eq!(render.samples.len(), 4);
    assert!(render.samples.iter().any(|&s| s != 0.0));
    assert!(render.samples.iter().all(|s| s.is_finite()));
}

#[test]
fn square_lfo_quantizes_degree_to_diatonic_midi() {
    // A square LFO alternates between degree `slot` and degree `slot + 2`.
    // With `dur=2s` and a 1 s period, each voice sees both halves.
    for (slot, early, late) in [("0", 0.64, 0.60), ("1", 0.65, 0.62)] {
        let render = render_ok(&format!(
            "bpm=120 step=1b sr=1000\n~sq: lfo shape=square period=1s sync=key\n{PROBE_BLOCK}&0: {slot}\n: probe degree=&0+(~sq+1) dur=2s\n"
        ));
        assert_eq!(render.samples.len(), 2000);
        assert_close(render.samples[0], early);
        assert_close(render.samples[1999], late);
    }
}

#[test]
fn compound_degree_expression_composes_in_degree_space() {
    // A slide plus an envelope: `~glide<&0` binds tightly, so the envelope
    // (+2 degrees) adds in degree space on top of the 0 -> 4 slide, tracing
    // degrees 2 (E4, 64) -> 4 (G4, 67) at midpoint -> 6 (B4, 71) on arrival.
    let render = render_ok(&format!(
        "bpm=120 step=1s sr=1000\n~glide: slide dur=0.5s:lin\n~env: adsr attack=0s:lin decay=0s:lin sustain=1 release=0s:lin\n{PROBE_BLOCK}&0: 04\n&t: 01\n: probe degree=~glide<&0+~env*2 tie=&t\n"
    ));
    assert_eq!(render.samples.len(), 2000);
    assert_close(render.samples[0], 0.64);
    assert_close(render.samples[499], 0.64);
    assert_close(render.samples[750], 0.67);
    assert_close(render.samples[1000], 0.71);
    assert_close(render.samples[1999], 0.71);
}

#[test]
fn degree_transpose_composition_matches_raised_degree() {
    // `degree=0+~env*2 transpose=12` is an octave above `degree=0+~env*2`,
    // which in a major scale equals `degree=7+~env*2`.
    let transposed = render_ok(
        "bpm=120 step=1b sr=8000\n~env: adsr attack=0.1s:lin decay=0s:lin sustain=1 release=0.1s:lin\n: osc degree=0+~env*2 transpose=12 amp=0.5\n",
    );
    let raised = render_ok(
        "bpm=120 step=1b sr=8000\n~env: adsr attack=0.1s:lin decay=0s:lin sustain=1 release=0.1s:lin\n: osc degree=7+~env*2 amp=0.5\n",
    );
    assert_eq!(transposed.samples.len(), raised.samples.len());
    for (a, b) in transposed.samples.iter().zip(&raised.samples) {
        assert!((a - b).abs() < 1e-9, "{a} vs {b}");
    }
}

#[test]
fn degree_drives_filter_key_tracking() {
    // `$pitch` inside a block reads the mapped degree track, so `filter
    // track=1` follows a modulated degree.
    assert!(render(
        "bpm=120 step=1b sr=8000\n~env: adsr attack=0.1s:lin decay=0s:lin sustain=1 release=0.1s:lin\nblk:\nosc wave=saw pitch=$pitch\nfilter type=lp12 freq=800 q=2 track=1\ngain level=0.2\n\n: blk degree=0+~env*2\n"
    )
    .is_ok());
}

#[test]
fn degree_rests_produce_silence() {
    // A bare `.` degree rests every step.
    let bare = render_ok("bpm=120 step=1b sr=8\n: osc degree=. amp=0.5\n");
    assert!(bare.samples.iter().all(|&s| s == 0.0));
    // A rest in the only slot of a slide target also silences the command.
    let slot_rest = render_ok(
        "bpm=120 step=1b sr=8\n~glide: slide dur=0.1s:lin\n&0: .\n: osc degree=~glide<&0 amp=0.5\n",
    );
    assert!(slot_rest.samples.iter().all(|&s| s == 0.0));
}

#[test]
fn tied_rest_holds_degree_across_a_slide() {
    // `&0: 0.4` with `&t: 011`: the middle step is a tied rest that holds C4
    // while the arriving slide to G4 begins half a second before its onset.
    let render = render_ok(&format!(
        "bpm=120 step=1s sr=1000\n~glide: slide dur=0.5s:lin\n{PROBE_BLOCK}&0: 0.4\n&t: 011\n: probe degree=~glide<&0 tie=&t\n"
    ));
    assert_eq!(render.samples.len(), 3000);
    assert_close(render.samples[0], 0.60);
    assert_close(render.samples[1250], 0.60);
    assert_close(render.samples[1750], 0.64);
    assert_close(render.samples[2999], 0.67);
}

#[test]
fn tied_rest_holds_slot_while_degree_envelope_runs() {
    // `&0: 0.` holds 0 on the tied rest while `~env` keeps advancing, so the
    // rendered pitch still changes across the rest step.
    let render = render_ok(
        "bpm=120 step=1b sr=8000\n~env: adsr attack=0.2s:lin decay=0s:lin sustain=1 release=0s:lin\n&0: 0.\n&t: 01\n: osc degree=&0+~env*2 tie=&t dur=1s amp=0.4\n",
    );
    assert!(render.samples.iter().any(|&s| s != 0.0));
    assert!(render.samples.iter().all(|s| s.is_finite()));
}

#[test]
fn degree_slots_count_toward_command_length() {
    // `&0` appears only inside the slide target but still sets four notes.
    let render = render_ok(
        "bpm=120 step=1b sr=8\n~glide: slide dur=0.1s:lin\n&0: 0123\n: osc degree=~glide<&0 amp=0.5\n",
    );
    assert_eq!(render.samples.len(), 16);
}

#[test]
fn degree_error_cases() {
    // Note literals remain pitch-only.
    assert!(render("bpm=120 step=1b sr=8\n: osc degree=C4 amp=0.5\n").is_err());
    // `pitch` and `degree` stay mutually exclusive.
    assert!(render("bpm=120 step=1b sr=8\n: osc degree=0 pitch=C4 amp=0.5\n").is_err());
    // Scalar division by zero is caught eagerly even on a rest step.
    let rest = render("bpm=120 step=1b sr=8\n: osc degree=1/0 transpose=. amp=0.5\n").unwrap_err();
    assert!(
        rest.message.contains("division by zero"),
        "{}",
        rest.message
    );
    // Out-of-range scalar and dynamic degrees fail with the range error.
    let scalar =
        render("bpm=120 step=1b sr=8\n: osc degree=9007199254740992 amp=0.5\n").unwrap_err();
    assert!(
        scalar.message.contains("exactly representable range"),
        "{}",
        scalar.message
    );
    let dynamic = render(
        "bpm=120 step=1b sr=8\n~env: adsr attack=0.1s:lin decay=0s:lin sustain=1 release=0s:lin\n: osc degree=~env*9007199254740992 amp=0.5\n",
    )
    .unwrap_err();
    assert!(
        dynamic.message.contains("exactly representable range"),
        "{}",
        dynamic.message
    );
    // Slides apply to `slide` signals, not envelopes; and a bare slide needs a
    // direction.
    assert!(render(
        "bpm=120 step=1b sr=8\n~env: adsr attack=0s:lin decay=0s:lin sustain=1 release=0s:lin\n: osc degree=~env<0 amp=0.5\n"
    )
    .is_err());
    assert!(render(
        "bpm=120 step=1b sr=8\n~glide: slide dur=0.1s:lin\n: osc degree=~glide amp=0.5\n"
    )
    .is_err());
}

#[test]
fn multiple_inline_chord_literals_are_rejected() {
    for expr in ["C3:5+C4:m", "C3:m+C4:m", "C3,E3+G3,B3"] {
        let err = render(&format!(
            "bpm=120 step=1b sr=8000 ch=1\n: osc pitch={expr} amp=0.2\n"
        ))
        .unwrap_err();
        assert!(
            err.message.contains("multiple chord sources"),
            "{expr}: {}",
            err.message
        );
    }
}

#[test]
fn negative_modulated_osc_freq_is_clamped_cleanly() {
    let r = render_ok(
        "bpm=120 step=1b sr=8000 ch=1\n\
         ~l: lfo shape=sine rate=4hz sync=key\n\
         : osc wave=saw freq=100+~l*250 amp=0.4\n",
    );
    assert!(r.samples.iter().all(|s| s.is_finite() && s.abs() <= 1.0));
}

// --- Render progress and cooperative cancellation ---------------------------

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

use crate::progress::{NeverShutdown, RenderProgress, Shutdown};

#[derive(Default)]
struct RecordingProgress {
    total: AtomicU64,
    done: AtomicU64,
    set_total_calls: AtomicUsize,
    finish_calls: AtomicUsize,
    inc_before_total: AtomicBool,
}

impl RecordingProgress {
    fn total(&self) -> u64 {
        self.total.load(Ordering::SeqCst)
    }
    fn done(&self) -> u64 {
        self.done.load(Ordering::SeqCst)
    }
    fn set_total_calls(&self) -> usize {
        self.set_total_calls.load(Ordering::SeqCst)
    }
    fn finish_calls(&self) -> usize {
        self.finish_calls.load(Ordering::SeqCst)
    }
}

impl RenderProgress for RecordingProgress {
    fn set_total(&self, total: u64) {
        self.total.store(total, Ordering::SeqCst);
        self.set_total_calls.fetch_add(1, Ordering::SeqCst);
    }

    fn inc(&self, delta: u64) {
        if self.set_total_calls.load(Ordering::SeqCst) == 0 {
            self.inc_before_total.store(true, Ordering::SeqCst);
        }
        self.done.fetch_add(delta, Ordering::SeqCst);
    }

    fn finish(&self) {
        self.finish_calls.fetch_add(1, Ordering::SeqCst);
    }
}

struct AlwaysShutdown;
impl Shutdown for AlwaysShutdown {
    fn is_shutdown(&self) -> bool {
        true
    }
}

fn assert_progress_invariants(source: &str) {
    let progress = RecordingProgress::default();
    match super::render_with_progress(source, &progress, &NeverShutdown).unwrap() {
        RenderOutcome::Completed(_) => {}
        RenderOutcome::Cancelled => panic!("unexpectedly cancelled: {source}"),
    }
    assert_eq!(progress.set_total_calls(), 1, "{source}");
    assert!(
        !progress.inc_before_total.load(Ordering::SeqCst),
        "increment before set_total: {source}"
    );
    assert_eq!(progress.finish_calls(), 1, "{source}");
    assert_eq!(progress.done(), progress.total(), "{source}");
}

#[test]
fn fast_path_reports_exact_monotonic_progress() {
    assert_progress_invariants("bpm=120 step=1b sr=8000 ch=1\n: osc amp=0.3\n");
    // Two patterns separated by a blank line exercise the parallel pattern path.
    assert_progress_invariants(
        "bpm=120 step=1b sr=8000 ch=1\n: osc amp=0.3\n\n: osc amp=0.2\n",
    );
}

#[test]
fn bus_path_reports_exact_monotonic_progress() {
    // A defined `@verb` whose reverb tail feeds a defined `@master`, pushing
    // `@master`'s `active_end` past `score_samples`.
    assert_progress_invariants(
        "bpm=120 step=1b sr=8000 ch=1\n\
         : osc pitch=C4 amp=0.3 >>@verb\n\n\
         @verb: tail=0.3s\n\
         reverb decay=0.2s size=0.5 mix=0.5\n\n\
         @master:\n\
         limit ceiling=-0.3db\n",
    );
    // A defined bus that never receives input reports its whole budget.
    assert_progress_invariants(
        "bpm=120 step=1b sr=8000 ch=1\n\
         : osc pitch=C4 amp=0.3\n\n\
         @idle: tail=0.1s\n\
         reverb decay=0.1s size=0.5 mix=0.5\n",
    );
}

#[test]
fn cyclic_bus_error_never_starts_progress() {
    let progress = RecordingProgress::default();
    let result = super::render_with_progress(
        "bpm=120 step=1b sr=8000 ch=1\n\
         @a: >>@b\n\
         gain level=0.5\n\
         @b: >>@a\n\
         gain level=0.5\n\
         : osc amp=0.3 >>@a\n",
        &progress,
        &NeverShutdown,
    );
    assert!(result.is_err());
    assert_eq!(progress.set_total_calls(), 0);
    assert_eq!(progress.finish_calls(), 0);
}

#[test]
fn bus_path_cancels_mid_render_without_finish() {
    let progress = RecordingProgress::default();
    let outcome = super::render_with_progress(
        "bpm=120 step=1b sr=8000 ch=1\n\
         : osc pitch=C4 amp=0.3 >>@verb\n\n\
         @verb: tail=0.3s\n\
         reverb decay=0.2s size=0.5 mix=0.5\n\n\
         @master:\n\
         limit ceiling=-0.3db\n",
        &progress,
        &AlwaysShutdown,
    )
    .unwrap();
    assert!(matches!(outcome, RenderOutcome::Cancelled));
    assert_eq!(progress.set_total_calls(), 1);
    assert_eq!(progress.finish_calls(), 0);
    assert_eq!(progress.done(), 0);
}

#[test]
fn empty_score_reports_completion() {
    assert_progress_invariants("ch=1 sr=8000\n");
}

#[test]
fn parse_error_never_starts_progress() {
    let progress = RecordingProgress::default();
    let result = super::render_with_progress(": osc pitch=C4+&missing\n", &progress, &NeverShutdown);
    assert!(result.is_err());
    assert_eq!(progress.set_total_calls(), 0);
    assert_eq!(progress.finish_calls(), 0);
}

#[test]
fn shutdown_mid_render_returns_cancelled_without_finish() {
    let progress = RecordingProgress::default();
    let outcome =
        super::render_with_progress("ch=1 sr=8000\n: osc amp=0.3\n", &progress, &AlwaysShutdown)
            .unwrap();
    assert!(matches!(outcome, RenderOutcome::Cancelled));
    assert_eq!(progress.set_total_calls(), 1);
    assert_eq!(progress.finish_calls(), 0);
}

#[test]
fn db_sequences_and_signal_params_render() {
    let out = render("bpm=120 step=1b sr=8000 ch=1\n&a: [0db -6db -12db]\n: osc amp=&a\n")
        .unwrap();
    assert!(out.samples.iter().all(|s| s.is_finite()));
    // Audio-rate postfix `(expr)db`.
    let out = render(
        "bpm=120 step=1b sr=8000 ch=1\n~l: lfo shape=sine rate=2hz\n: osc amp=(~l-1)db\n",
    )
    .unwrap();
    assert!(out.samples.iter().all(|s| s.is_finite()));
    // The same value spelled as a plain linear scalar.
    let out = render("bpm=120 step=1b sr=8000 ch=1\n: osc amp=1\n").unwrap();
    assert!(out.samples.iter().all(|s| s.is_finite()));
    // Slide targets accept signed and parenthesized dB values.
    let out = render(
        "bpm=120 step=1b sr=8000 ch=1\n\
         ~g: slide dur=0.1s\n\
         : osc amp=~g<-6db\n\n\
         : osc amp=~g<(-6)db\n",
    )
    .unwrap();
    assert!(out.samples.iter().all(|s| s.is_finite()));
    // Constant-folded `(expr)db` works in compile-time delay sizing.
    let out = render(
        "bpm=120 step=1b sr=8000 ch=1\n\
         blk:\nosc\ndelay time=(-6)db*0.1s feedback=0.2 mix=0.5\ngain level=$amp\n\n\
         : blk amp=0.3\n",
    )
    .unwrap();
    assert!(out.samples.iter().all(|s| s.is_finite()));
}

#[test]
fn env_inside_postfix_db_extends_voice_release_tail() {
    let base = render(
        "bpm=120 step=1b sr=8000 ch=1\n\
         blk:\nosc\ngain level=0.2\n\n\
         : blk dur=0.1s\n",
    )
    .unwrap();
    let tailed = render(
        "bpm=120 step=1b sr=8000 ch=1\n\
         ~e: env attack=0s decay=0s sustain=1 release=0.5s\n\
         blk:\nosc\ngain level=(~e*6-18)db\n\n\
         : blk dur=0.1s\n",
    )
    .unwrap();
    assert!(
        tailed.samples.len() > base.samples.len(),
        "expected release tail extension: {} <= {}",
        tailed.samples.len(),
        base.samples.len()
    );
}

#[test]
fn post_bus_db_wrapping_a_slot_is_rejected() {
    let err = render(
        "bpm=120 step=1b sr=8000 ch=1\n&a: 0.5\nblk:\nosc\nbus\ngain level=(&a)db\n\n: blk\n",
    )
    .unwrap_err();
    assert!(
        err.message.contains("not allowed after bus") || err.message.contains("after bus"),
        "{}",
        err.message
    );
}

#[test]
fn compound_modulation_matches_scalar_feedback_path() {
    // Steps of 408 samples and a silent prefix exercise all three clock origins and
    // partial blocks. Reading and discarding feedback forces scalar execution.
    let score = "sr=8000 ch=2 step=51ms
~a: lfo shape=rand.smooth rate=17.3 sync=free seed=32
~b: lfo shape=sine rate=3.1 sync=pattern
~c: ramp dur=80ms from=0 to=1 sync=key
~e: adsr attack=8ms:s decay=11ms sustain=0.8 release=6ms:exp
~glide: slide dur=23ms

tone:
lfo shape=tri rate=71 >x
gain level=($pitch+~a-~b*~c)*~e*($amp+0.01*$x)

: osc amp=0

&notes: [. C4 E4 G4]
&vel: [0 0.002 0.003 0.005]
&tie: [0 0 1 0]
: tone pitch=~glide<&notes transpose=0.2*~b amp=&vel tie=&tie
";
    let block = render_ok(score);
    let scalar = render_ok(&score.replace(">x", ">x\n<x\ndrop"));
    assert!(block.samples.iter().any(|&v| v != 0.0));
    assert_eq!(block.samples, scalar.samples);
}

#[test]
fn in_place_command_bus_preserves_stereo_notes_and_tail() {
    let source = "sr=8000 ch=2 step=60ms
keys:
osc pitch=$pitch phase=free amp=0.1
bus unison=3 spread=0.9 detune=0.1 tail=0.3s
delay type=pingpong time=21ms feedback=0.4 mix=0.5

&notes: [. C4 E4]
: keys pitch=&notes dur=92ms
";
    let plain = render_ok(source);
    let routed = render_ok(&format!("{source}\n@master:\ngain level=1\n"));
    assert!(plain.samples.len() > 2 * 8000 * 212 / 1000);
    assert_eq!(plain.samples, routed.samples);
}
