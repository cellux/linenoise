//! End-to-end tests that exercise the `lnc` binary.

use std::path::Path;
use std::process::{Command, Output};

use linenoise::cli::USAGE;

fn lnc() -> Command {
    Command::new(env!("CARGO_BIN_EXE_lnc"))
}

fn run(args: &[&str]) -> Output {
    lnc().args(args).output().expect("failed to run lnc")
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// Write a small valid score and return its path.
fn write_score(dir: &Path, name: &str, source: &str) -> std::path::PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, source).unwrap();
    path
}

/// Smoke test for default output metadata (48 kHz, 16-bit stereo WAV) and
/// platform-independent sample properties.
#[test]
fn golden_smoke_test() {
    let dir = tempfile::tempdir().unwrap();
    let source = write_score(
        dir.path(),
        "first.ln",
        "bpm=120 step=1b\n\n&0: 01234567\n: osc pitch=C4+&0\n",
    );
    let wav = dir.path().join("first.wav");

    let output = run(&[source.to_str().unwrap(), "-o", wav.to_str().unwrap()]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    assert!(wav.exists());

    let reader = hound::WavReader::open(&wav).unwrap();
    let spec = reader.spec();
    assert_eq!(spec.channels, 2);
    assert_eq!(spec.sample_rate, 48000);
    assert_eq!(spec.bits_per_sample, 16);
    assert_eq!(spec.sample_format, hound::SampleFormat::Int);
    // 8 steps of 0.5 s at 48 kHz.
    assert_eq!(reader.duration(), 192_000);

    let samples: Vec<i16> = reader.into_samples::<i16>().map(|s| s.unwrap()).collect();
    assert_eq!(samples.len(), 192_000 * 2);
    // First sample is sin(0) = 0 in both channels.
    assert_eq!(samples[0], 0);
    assert_eq!(samples[1], 0);
    // Stereo duplicates the mono mix.
    for frame in samples.chunks(2).take(1000) {
        assert_eq!(frame[0], frame[1]);
    }
    // There is actual signal, and it stays in range.
    assert!(samples.iter().any(|&s| s != 0));
}

#[test]
fn output_option_is_accepted_before_or_after_input() {
    let dir = tempfile::tempdir().unwrap();
    let source = write_score(dir.path(), "song.ln", "ch=1 sr=8000\n: osc amp=0.5\n");

    let after = dir.path().join("after.wav");
    let output = run(&[source.to_str().unwrap(), "-o", after.to_str().unwrap()]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    assert!(after.exists());

    let before = dir.path().join("before.wav");
    let output = run(&["-o", before.to_str().unwrap(), source.to_str().unwrap()]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    assert!(before.exists());
}

#[test]
fn output_path_is_used_exactly() {
    let dir = tempfile::tempdir().unwrap();
    let source = write_score(dir.path(), "song.ln", "ch=1 sr=8000\n: osc amp=0.5\n");
    // No extension is derived or appended.
    let destination = dir.path().join("mix");

    let output = run(&[
        "-o",
        destination.to_str().unwrap(),
        source.to_str().unwrap(),
    ]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    assert!(destination.exists());
    assert!(!dir.path().join("mix.wav").exists());
    assert!(!dir.path().join("song.wav").exists());

    let reader = hound::WavReader::open(&destination).unwrap();
    assert_eq!(reader.spec().sample_rate, 8000);
}

#[test]
fn extensionless_input_falls_back_to_ln() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("track.ln"),
        "bpm=120 step=1b\n: osc amp=0.5\n",
    )
    .unwrap();

    let input = dir.path().join("track");
    let destination = dir.path().join("out.wav");
    let output = run(&["-o", destination.to_str().unwrap(), input.to_str().unwrap()]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    assert!(destination.exists());
    assert!(!dir.path().join("track.wav").exists());
    assert!(!dir.path().join("track.ln.wav").exists());
}

#[test]
fn watch_requires_the_input_to_exist_before_starting() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("nope");

    // Missing input is resolved before watch mode is entered, so this never
    // blocks on an audio device or a watcher.
    for args in [
        vec!["-w", missing.to_str().unwrap()],
        vec![missing.to_str().unwrap(), "--watch"],
    ] {
        let output = run(&args);
        assert!(!output.status.success(), "case {:?} should fail", args);
        assert!(stderr(&output).contains("not found"));
    }
}

#[test]
fn watch_and_output_are_rejected_before_touching_the_destination() {
    let dir = tempfile::tempdir().unwrap();
    let source = write_score(dir.path(), "song.ln", "ch=1 sr=8000\n: osc amp=0.5\n");
    let destination = dir.path().join("out.wav");

    let output = run(&[
        "-w",
        source.to_str().unwrap(),
        "-o",
        destination.to_str().unwrap(),
    ]);
    assert!(!output.status.success());
    assert!(stderr(&output).contains(USAGE));
    assert!(!destination.exists());
}

#[test]
fn missing_input_reports_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("nope");
    let output = run(&[missing.to_str().unwrap()]);
    assert!(!output.status.success());
    assert!(stderr(&output).contains("not found"));
}

#[test]
fn argument_errors_report_usage() {
    let cases: Vec<Vec<&str>> = vec![
        vec![],
        vec!["-o"],
        vec!["-o", "a.wav", "-o", "b.wav", "song.ln"],
        vec!["--help", "song.ln"],
        vec!["-x", "song.ln"],
        vec!["a.ln", "b.ln"],
        vec!["-w", "-w", "song.ln"],
        vec!["--watch", "song.ln", "--watch"],
        vec!["-w", "-o", "out.wav", "song.ln"],
        vec!["-o", "out.wav", "-w", "song.ln"],
    ];

    for case in cases {
        let output = run(&case);
        assert!(!output.status.success(), "case {:?} should fail", case);
        assert!(
            stderr(&output).contains(USAGE),
            "case {:?} stderr: {}",
            case,
            stderr(&output)
        );
    }
}

#[test]
fn default_invocation_never_derives_a_wav() {
    let dir = tempfile::tempdir().unwrap();
    // Keep this playback-path smoke test silent when a real audio device is
    // available.
    let source = write_score(dir.path(), "song.ln", "ch=1 sr=8000\n: osc amp=0\n");

    // No audio device is required: playback may fail, but the input-derived
    // `song.wav` must never appear.
    let _ = run(&[source.to_str().unwrap()]);
    assert!(!dir.path().join("song.wav").exists());
}

#[test]
fn invalid_source_leaves_no_output() {
    let dir = tempfile::tempdir().unwrap();
    let source = write_score(dir.path(), "bad.ln", ": osc pitch=C4+&missing\n");
    let destination = dir.path().join("bad.wav");

    let output = run(&[
        source.to_str().unwrap(),
        "-o",
        destination.to_str().unwrap(),
    ]);
    assert!(!output.status.success());
    assert!(stderr(&output).contains("bad.ln"));
    assert!(!destination.exists());
}

#[test]
fn failure_does_not_replace_an_existing_output() {
    let dir = tempfile::tempdir().unwrap();
    let source = write_score(dir.path(), "song.ln", "bpm=120 step=1b\n: osc amp=2\n");
    let destination = dir.path().join("song.wav");
    std::fs::write(&destination, b"original").unwrap();

    let output = run(&[
        source.to_str().unwrap(),
        "-o",
        destination.to_str().unwrap(),
    ]);
    assert!(!output.status.success());
    assert!(stderr(&output).contains("out of range"));
    assert_eq!(std::fs::read(&destination).unwrap(), b"original");
}

#[test]
fn success_replaces_an_existing_output() {
    let dir = tempfile::tempdir().unwrap();
    let source = write_score(
        dir.path(),
        "song.ln",
        "bpm=120 step=1b sr=8000\n: osc amp=0.5\n",
    );
    let destination = dir.path().join("song.wav");
    std::fs::write(&destination, b"original").unwrap();

    let output = run(&[
        source.to_str().unwrap(),
        "-o",
        destination.to_str().unwrap(),
    ]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));

    let reader = hound::WavReader::open(&destination).unwrap();
    assert_eq!(reader.spec().sample_rate, 8000);
    assert_ne!(std::fs::read(&destination).unwrap(), b"original");
}

#[test]
fn scale_degree_syntax_renders_to_wav() {
    let dir = tempfile::tempdir().unwrap();
    let source = write_score(
        dir.path(),
        "scales.ln",
        "bpm=120 step=1b sr=8000\nscale=minor root=D4 mode=1\n&0: 0123456\n: osc degree=&0 amp=0.2\n",
    );
    let destination = dir.path().join("scales.wav");

    let output = run(&[
        source.to_str().unwrap(),
        "-o",
        destination.to_str().unwrap(),
    ]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));

    let reader = hound::WavReader::open(&destination).unwrap();
    // Seven steps of 0.5 s at 8 kHz.
    assert_eq!(reader.duration(), 7 * 4000);
}

#[test]
fn modulated_degree_renders_to_wav() {
    let dir = tempfile::tempdir().unwrap();
    let source = write_score(
        dir.path(),
        "moddegree.ln",
        "bpm=120 step=1b sr=8000\nscale=minor\n~glide: slide dur=0.25s:lin\n~vib: lfo shape=sine rate=5hz sync=key\n&melody: 0.4\n&t: 011\n: osc degree=~glide<&melody+~vib*0.1 tie=&t amp=0.3\n",
    );
    let destination = dir.path().join("moddegree.wav");

    let output = run(&[
        source.to_str().unwrap(),
        "-o",
        destination.to_str().unwrap(),
    ]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));

    let reader = hound::WavReader::open(&destination).unwrap();
    assert_eq!(reader.spec().sample_rate, 8000);
    // Three steps of 0.5 s at 8 kHz.
    assert_eq!(reader.duration(), 3 * 4000);

    let samples: Vec<i16> = reader.into_samples::<i16>().map(|s| s.unwrap()).collect();
    assert!(samples.iter().any(|&s| s != 0));
}

#[test]
fn sequential_patterns_concatenate_in_wav_output() {
    let dir = tempfile::tempdir().unwrap();
    // Two one-step patterns separated by a blank line: the WAV is two steps
    // long, not one, because patterns render in source order.
    let source = write_score(
        dir.path(),
        "patterns.ln",
        "bpm=120 step=1b sr=8000\n: osc pitch=C4 amp=0.4\n\n: osc pitch=G4 amp=0.4\n",
    );
    let destination = dir.path().join("patterns.wav");

    let output = run(&[
        source.to_str().unwrap(),
        "-o",
        destination.to_str().unwrap(),
    ]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));

    let reader = hound::WavReader::open(&destination).unwrap();
    assert_eq!(reader.spec().sample_rate, 8000);
    assert_eq!(reader.duration(), 2 * 4000);
}

#[test]
fn shorter_concurrent_command_cycles_to_fill_the_pattern() {
    let dir = tempfile::tempdir().unwrap();
    // A 16-half-step upper line (4 s) and a two-note pedal in the same pattern.
    let source = write_score(
        dir.path(),
        "loop.ln",
        "bpm=120 step=0.5b sr=8000\n&0: 450.452.451.450.\n&1: 02\n: osc pitch=C4+&0 dur=0.25s amp=0.1\n: osc pitch=C3+&1 amp=0.4\n",
    );
    let wav = dir.path().join("loop.wav");

    let output = run(&[source.to_str().unwrap(), "-o", wav.to_str().unwrap()]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));

    let reader = hound::WavReader::open(&wav).unwrap();
    assert_eq!(reader.spec().channels, 2);
    assert_eq!(reader.spec().sample_rate, 8000);
    // 16 half-steps of 0.5 s = 4 s.
    assert_eq!(reader.duration(), 32_000);

    let samples: Vec<i16> = reader.into_samples::<i16>().map(|s| s.unwrap()).collect();
    // The pedal cycles past the first second instead of dropping out, so the
    // peak stays at the summed 0.5 amplitude rather than falling to 0.1.
    let after_one_second = &samples[8_000 * 2..];
    let peak = after_one_second.iter().map(|s| s.abs()).max().unwrap();
    assert!(peak > 13_000, "peak was {peak}");
}

#[test]
fn mono_output_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let source = write_score(dir.path(), "mono.ln", "ch=1 sr=8000\n: osc amp=0.5\n");
    let destination = dir.path().join("mono.wav");

    let output = run(&[
        source.to_str().unwrap(),
        "-o",
        destination.to_str().unwrap(),
    ]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));

    let reader = hound::WavReader::open(&destination).unwrap();
    assert_eq!(reader.spec().channels, 1);
    assert_eq!(reader.duration(), 4000);
}

#[test]
fn selection_markers_limit_wav_output() {
    let dir = tempfile::tempdir().unwrap();
    // The first two patterns are discarded; only the selected G4 pattern is
    // rendered, and it starts at time zero.
    let source = write_score(
        dir.path(),
        "selection.ln",
        "bpm=120 step=1b sr=8000\n: osc pitch=C4 amp=0.4\n\n: osc pitch=D4 amp=0.4\n/\n: osc pitch=G4 amp=0.4\n",
    );
    let destination = dir.path().join("selection.wav");
    let output = run(&[
        source.to_str().unwrap(),
        "-o",
        destination.to_str().unwrap(),
    ]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));

    // The selected render is byte-identical to rendering only the selected
    // command on its own.
    let plain_source = write_score(
        dir.path(),
        "plain.ln",
        "bpm=120 step=1b sr=8000\n: osc pitch=G4 amp=0.4\n",
    );
    let plain = dir.path().join("plain.wav");
    let output = run(&[
        plain_source.to_str().unwrap(),
        "-o",
        plain.to_str().unwrap(),
    ]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));

    let reader = hound::WavReader::open(&destination).unwrap();
    assert_eq!(reader.spec().sample_rate, 8000);
    // One step of 0.5 s at 8 kHz.
    assert_eq!(reader.duration(), 4000);
    assert_eq!(
        std::fs::read(&destination).unwrap(),
        std::fs::read(&plain).unwrap()
    );
}

#[test]
fn end_marker_selects_the_prefix_and_stops_parsing() {
    let dir = tempfile::tempdir().unwrap();
    // The trailing malformed source is never parsed or validated.
    let source = write_score(
        dir.path(),
        "prefix.ln",
        "bpm=120 step=1b sr=8000\n: osc pitch=C4 amp=0.4\n.\n: osc pitch=G4 amp=0.4\n",
    );
    let destination = dir.path().join("prefix.wav");
    let output = run(&[
        source.to_str().unwrap(),
        "-o",
        destination.to_str().unwrap(),
    ]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));

    let reader = hound::WavReader::open(&destination).unwrap();
    assert_eq!(reader.duration(), 4000);
}

#[test]
fn failed_selection_leaves_existing_output_untouched() {
    let dir = tempfile::tempdir().unwrap();
    // The selected command references an undefined slot, so compilation fails.
    let source = write_score(
        dir.path(),
        "bad.ln",
        "bpm=120 step=1b sr=8000\n: osc amp=0.4\n/\n: osc pitch=C4+&z\n",
    );
    let destination = dir.path().join("out.wav");
    std::fs::write(&destination, b"original").unwrap();

    let output = run(&[
        source.to_str().unwrap(),
        "-o",
        destination.to_str().unwrap(),
    ]);
    assert!(!output.status.success());
    assert!(stderr(&output).contains("undefined slot"));
    assert_eq!(std::fs::read(&destination).unwrap(), b"original");
}

#[test]
fn absolute_durations_render_to_wav() {
    let dir = tempfile::tempdir().unwrap();
    // Four notes with durations 0.25, 0.5, 0.75 and 1 beat. Onset spacing is
    // still one beat per note, so the pattern is four steps (2 s = 16000).
    let source = write_score(
        dir.path(),
        "durations.ln",
        "bpm=120 step=1b sr=8000\n&0: 0470\n&1: 1234\n: osc pitch=C4+&0 dur=0.25b*&1 amp=0.2\n",
    );
    let destination = dir.path().join("durations.wav");
    let output = run(&[
        source.to_str().unwrap(),
        "-o",
        destination.to_str().unwrap(),
    ]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));

    let reader = hound::WavReader::open(&destination).unwrap();
    assert_eq!(reader.spec().sample_rate, 8000);
    assert_eq!(reader.duration(), 16_000);
}

#[test]
fn dur_one_matches_default_in_wav_output() {
    let dir = tempfile::tempdir().unwrap();
    let plain = write_score(
        dir.path(),
        "plain.ln",
        "bpm=120 step=1b sr=8000\n&0: 0470\n: osc pitch=C4+&0 amp=0.3\n",
    );
    let explicit = write_score(
        dir.path(),
        "explicit.ln",
        "bpm=120 step=1b sr=8000\n&0: 0470\n: osc pitch=C4+&0 dur=$step amp=0.3\n",
    );
    let plain_wav = dir.path().join("plain.wav");
    let explicit_wav = dir.path().join("explicit.wav");

    for (source, destination) in [(&plain, &plain_wav), (&explicit, &explicit_wav)] {
        let output = run(&[
            source.to_str().unwrap(),
            "-o",
            destination.to_str().unwrap(),
        ]);
        assert!(output.status.success(), "stderr: {}", stderr(&output));
    }

    assert_eq!(
        std::fs::read(&plain_wav).unwrap(),
        std::fs::read(&explicit_wav).unwrap()
    );
}

#[test]
fn invalid_duration_leaves_existing_output_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let source = write_score(dir.path(), "bad.ln", "bpm=120 step=1b\n: osc dur=0s\n");
    let destination = dir.path().join("out.wav");
    std::fs::write(&destination, b"original").unwrap();

    let output = run(&[
        source.to_str().unwrap(),
        "-o",
        destination.to_str().unwrap(),
    ]);
    assert!(!output.status.success());
    assert!(stderr(&output).contains("duration"));
    assert_eq!(std::fs::read(&destination).unwrap(), b"original");
}

#[test]
fn output_path_keeps_directory() {
    let dir = tempfile::tempdir().unwrap();
    let nested = dir.path().join("nested");
    std::fs::create_dir(&nested).unwrap();
    let source = write_score(
        &nested,
        "song.ln",
        "bpm=120 step=1b sr=8000\n: osc amp=0.5\n",
    );
    let destination = nested.join("out.wav");

    let output = run(&[
        source.to_str().unwrap(),
        "-o",
        destination.to_str().unwrap(),
    ]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    assert!(Path::new(&destination).exists());
}

#[test]
fn multiline_continuation_renders_to_wav() {
    let dir = tempfile::tempdir().unwrap();
    let source = write_score(
        dir.path(),
        "multiline.ln",
        "bpm=120 step=1b sr=8000\n&melody: 0246\n: osc pitch=C4+&melody \\\n       amp=0.25 \\\n       dur=0.5b\n",
    );
    let wav = dir.path().join("multiline.wav");
    let output = run(&[source.to_str().unwrap(), "-o", wav.to_str().unwrap()]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));

    let reader = hound::WavReader::open(&wav).unwrap();
    assert_eq!(reader.spec().sample_rate, 8000);
    assert_eq!(reader.duration(), 16_000);
}

#[test]
fn block_instrument_renders_mono_and_stereo_to_wav() {
    let dir = tempfile::tempdir().unwrap();
    let source = "\
bpm=120 step=0.25b sr=12000 ch=2 scale=minor root=D4
~amp: adsr attack=5ms decay=40ms:exp sustain=0.6 release=40ms:exp
~pan: lfo shape=sine period=1b sync=free

voice:
osc wave=${wave=saw} pitch=$pitch detune=0.05
filter type=lp24 freq=${cutoff=1200} q=1.4 drive=0.1 track=0.5
gain level=$amp*~amp
bus unison=2 detune=0.15 spread=0.9 tail=0.2s
distort type=soft drive=0.2 cutoff=5000 level=0.5
eq freq=900 gain=1db q=1 tone=0.1
phaser stages=4 depth=0.5 rate=0.5 feedback=0.2 mix=0.3
pan pos=~pan*0.5
delay type=pingpong time=1/4b feedback=0.2 mix=0.2
chorus voices=2 delay=10ms depth=0.2 rate=0.4 level=0.2

&0: 047
: voice degree=&0 amp=0.2
";

    let stereo = write_score(dir.path(), "block_stereo.ln", source);
    let wav = dir.path().join("block_stereo.wav");
    let output = run(&[stereo.to_str().unwrap(), "-o", wav.to_str().unwrap()]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    let reader = hound::WavReader::open(&wav).unwrap();
    assert_eq!(reader.spec().channels, 2);
    let duration = reader.duration();
    let samples: Vec<i16> = reader.into_samples::<i16>().map(|s| s.unwrap()).collect();
    // Interleaved stereo: exactly two samples per frame, with stereo spread.
    assert_eq!(samples.len() as u32, duration * 2);
    assert!(samples.chunks(2).any(|f| f[0] != f[1]));

    let mono = write_score(dir.path(), "block_mono.ln", &source.replace("ch=2", "ch=1"));
    let wav = dir.path().join("block_mono.wav");
    let output = run(&[mono.to_str().unwrap(), "-o", wav.to_str().unwrap()]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    let reader = hound::WavReader::open(&wav).unwrap();
    assert_eq!(reader.spec().channels, 1);
    assert_eq!(reader.duration(), duration);
}

#[test]
fn envelope_release_tails_extend_the_wav() {
    let dir = tempfile::tempdir().unwrap();
    // Logical end 0.5 s (4000 samples); the 0.5 s release tail extends the WAV
    // to 1 s (8000 samples).
    let source = write_score(
        dir.path(),
        "env.ln",
        "bpm=120 step=1b sr=8000\n~env: adsr attack=0s:lin decay=0s:lin sustain=1 release=0.5s:lin\n: osc pitch=C4 dur=0.5s amp=~env\n",
    );
    let wav = dir.path().join("env.wav");
    let output = run(&[source.to_str().unwrap(), "-o", wav.to_str().unwrap()]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));

    let reader = hound::WavReader::open(&wav).unwrap();
    assert_eq!(reader.duration(), 8000);
}

#[test]
fn env_shapes_render_to_wav() {
    let dir = tempfile::tempdir().unwrap();
    // Pattern one: a one-shot `AHD` rings 0.6 s past a 0.25 s gate. Pattern
    // two: a gated `AHDSR` releases 0.5 s after its 0.25 s gate, ending at
    // 0.25 + 0.25 + 0.5 = 1 s into the score.
    let source = write_score(
        dir.path(),
        "env_shapes.ln",
        "bpm=120 step=0.25s sr=8000\n~pluck: env attack=0.1s hold=0.1s decay=0.4s\n: osc pitch=C4 dur=0.25s amp=~pluck*0.4\n\n~pad: env attack=0.1s hold=0.05s decay=0.1s sustain=0.5 release=0.5s\n: osc pitch=E4 dur=0.25s amp=~pad*0.4\n",
    );
    let wav = dir.path().join("env_shapes.wav");
    let output = run(&[source.to_str().unwrap(), "-o", wav.to_str().unwrap()]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));

    let reader = hound::WavReader::open(&wav).unwrap();
    assert_eq!(reader.spec().channels, 2);
    assert_eq!(reader.duration(), 8000);
    let samples: Vec<i16> = reader.into_samples::<i16>().map(|s| s.unwrap()).collect();
    assert!(samples.iter().any(|&s| s != 0));
}

#[test]
fn tied_voices_render_to_wav() {
    let dir = tempfile::tempdir().unwrap();
    let source = write_score(
        dir.path(),
        "ties.ln",
        "bpm=120 step=1b sr=8000\n&0: 012\n&t: 011\n: osc pitch=C4+&0 tie=&t amp=0.4\n",
    );
    let wav = dir.path().join("ties.wav");
    let output = run(&[source.to_str().unwrap(), "-o", wav.to_str().unwrap()]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));

    let reader = hound::WavReader::open(&wav).unwrap();
    // Three steps of 0.5 s at 8 kHz.
    assert_eq!(reader.duration(), 12_000);
}

#[test]
fn variables_and_command_local_overrides_render_to_wav() {
    let dir = tempfile::tempdir().unwrap();
    // `tempo` is an ordinary helper variable; the command overrides only its
    // own `bpm`, so the following pattern still uses the global tempo.
    let source = write_score(
        dir.path(),
        "vars.ln",
        "bpm=120 step=1b sr=8000\ntempo=60\n&0: 01\n: osc pitch=C4+&0 bpm=$tempo amp=0.4\n\n: osc pitch=C4 amp=0.4\n",
    );
    let wav = dir.path().join("vars.wav");
    let output = run(&[source.to_str().unwrap(), "-o", wav.to_str().unwrap()]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));

    let reader = hound::WavReader::open(&wav).unwrap();
    assert_eq!(reader.spec().sample_rate, 8000);
    // First pattern: two one-second steps (local bpm=60) = 16000 samples.
    // Second pattern: one half-second step = 4000 samples, starting at 16000.
    assert_eq!(reader.duration(), 20_000);
}

#[test]
fn bare_colon_definitions_are_rejected_with_a_line() {
    let dir = tempfile::tempdir().unwrap();
    let source = write_score(
        dir.path(),
        "bare.ln",
        "bpm=120 step=1b sr=8000\n0: 0123\n: osc pitch=C4+&0 amp=0.4\n",
    );
    let output = run(&[source.to_str().unwrap()]);
    assert!(!output.status.success());
    let message = stderr(&output);
    assert!(message.contains("bare.ln:2:"), "stderr: {message}");
    assert!(
        message.contains("bare colon definition"),
        "stderr: {message}"
    );
}

#[test]
fn general_signal_expressions_render_to_wav() {
    let dir = tempfile::tempdir().unwrap();
    // A slot-backed pitch target, a modulatable transpose, and an amp envelope
    // scaled by a slot combine into one signal expression.
    let source = write_score(
        dir.path(),
        "signal.ln",
        "bpm=120 step=1b sr=8000\n&notes: 0479\n&ties: 0111\n&shift: 0002\n~env: adsr attack=0s:lin decay=0s:lin sustain=1 release=0.5s:lin\n~glide: slide dur=0.25s:lin\n: osc pitch=~glide<(C4+&notes) transpose=~glide<&shift tie=&ties amp=~env*0.4\n",
    );
    let wav = dir.path().join("signal.wav");
    let output = run(&[source.to_str().unwrap(), "-o", wav.to_str().unwrap()]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));

    let reader = hound::WavReader::open(&wav).unwrap();
    assert_eq!(reader.spec().sample_rate, 8000);
    // Four 0.5 s steps = 2 s, plus a 0.5 s release tail = 2.5 s.
    assert_eq!(reader.duration(), 20_000);
}

#[test]
fn taps_and_feedback_render_to_wav() {
    let dir = tempfile::tempdir().unwrap();
    let source = write_score(
        dir.path(),
        "taps.ln",
        "bpm=120 step=1b sr=8000\nblk:\nosc pitch=$pitch >x\ngain level=$amp\nfilter freq=800+$x*400\n\n: blk pitch=C4 amp=0.3\n",
    );
    let wav = dir.path().join("taps.wav");
    let output = run(&[source.to_str().unwrap(), "-o", wav.to_str().unwrap()]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));

    let reader = hound::WavReader::open(&wav).unwrap();
    assert_eq!(reader.spec().sample_rate, 8000);
    assert!(reader.duration() > 0);
}

#[test]
fn cv_words_render_to_wav() {
    let dir = tempfile::tempdir().unwrap();
    let source = write_score(
        dir.path(),
        "cv.ln",
        "bpm=120 step=1b sr=8000\nblk:\nlfo shape=square rate=3 >>t\nosc pitch=$pitch\n$t\nsh threshold=0\nslew rise=1ms fall=5ms\nfollow attack=1ms release=10ms\ngain level=$amp\n\n: blk pitch=C4 amp=0.3\n",
    );
    let wav = dir.path().join("cv.wav");
    let output = run(&[source.to_str().unwrap(), "-o", wav.to_str().unwrap()]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    assert!(hound::WavReader::open(&wav).unwrap().duration() > 0);
}

#[test]
fn bus_routing_and_master_render_to_wav() {
    let dir = tempfile::tempdir().unwrap();
    let source = write_score(
        dir.path(),
        "buses.ln",
        "bpm=120 step=1b sr=8000\n@drums: >>@sub\ndelay time=1/8b feedback=0.2 mix=0.4\n\n@sub:\ngain level=0.8\n\n: osc pitch=C4 amp=0.3 >>@drums >@sub*0.2\n\n@master:\ngain level=0.9\n",
    );
    let wav = dir.path().join("buses.wav");
    let output = run(&[source.to_str().unwrap(), "-o", wav.to_str().unwrap()]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    assert!(hound::WavReader::open(&wav).unwrap().duration() > 0);
}

#[test]
fn sidechain_routing_renders_to_wav() {
    let dir = tempfile::tempdir().unwrap();
    let source = write_score(
        dir.path(),
        "sidechain.ln",
        "bpm=120 step=1b sr=8000\n@bass:\n@kick >>s\ncompress threshold=-20db ratio=6 attack=1ms release=50ms sidechain=$s\ngain level=0.5\n\n: osc pitch=C2 amp=0.5 >>@kick\n: osc pitch=C3 amp=0.4 >>@bass\n",
    );
    let wav = dir.path().join("sidechain.wav");
    let output = run(&[source.to_str().unwrap(), "-o", wav.to_str().unwrap()]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    assert!(hound::WavReader::open(&wav).unwrap().duration() > 0);
}

#[test]
fn undefined_bus_is_reported_with_a_line() {
    let dir = tempfile::tempdir().unwrap();
    let source = write_score(
        dir.path(),
        "typo.ln",
        "bpm=120 step=1b sr=8000\n: osc pitch=C4 amp=0.3 >>@drusm\n",
    );
    let output = run(&[source.to_str().unwrap()]);
    assert!(!output.status.success());
    let message = stderr(&output);
    assert!(message.contains("undefined bus"), "stderr: {message}");
}

#[test]
fn extended_dsp_blocks_render_to_wav() {
    let dir = tempfile::tempdir().unwrap();
    let source = write_score(
        dir.path(),
        "extended.ln",
        "bpm=120 step=1b sr=8000 ch=2\n\
         ~lfo: lfo shape=sine rate=0.5\n\n\
         blk:\n\
         osc wave=saw pitch=$pitch\n\
         fold drive=2 symmetry=0.2 mix=1\n\
         comb time=7ms feedback=0.4 damp=0.2 mix=0.6\n\
         allpass time=3ms feedback=0.3 mix=0.4\n\
         formant vowel=a shift=3 q=1.5 mix=0.7\n\
         dcblock freq=25\n\
         filter type=notch freq=900 q=2 drive=0.1\n\
         filter type=hp24 freq=200 q=0.7\n\
         filter type=ap12 freq=600\n\
         eq type=lowshelf freq=300 gain=3db q=1\n\
         eq type=highshelf freq=3000 gain=-4db q=1\n\
         gain level=$amp\n\
         bus tail=2s\n\
         delay time=1/8b+~lfo*4ms feedback=0.3 mix=0.5\n\
         diffuse size=1 decay=0.5 mix=0.5\n\
         reverb decay=1s size=1 predelay=10ms damp=0.4 mod=0.2 width=0.8 mix=0.5\n\
         width amount=1.4 bass.mono=120\n\
         haas time=12ms mix=0.5\n\
         compress threshold=-18db ratio=4 knee=6db mix=0.8 sc.hpf=80\n\
         transient attack=0.3 sustain=-0.2 speed=1\n\
         gate threshold=-40db range=-60db ratio=6 attack=2ms hold=10ms release=80ms\n\
         limit ceiling=-0.5db gain=3db release=40ms lookahead=2ms\n\
         clip ceiling=-0.2db drive=2db knee=0.3\n\n\
         : blk pitch=C4 amp=0.2\n",
    );
    let wav = dir.path().join("extended.wav");
    let output = run(&[source.to_str().unwrap(), "-o", wav.to_str().unwrap()]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    assert!(hound::WavReader::open(&wav).unwrap().duration() > 0);
}

#[test]
fn stereo_split_and_merge_render_to_wav() {
    let dir = tempfile::tempdir().unwrap();
    let source = write_score(
        dir.path(),
        "splits.ln",
        "bpm=120 step=1b sr=8000 ch=2\n\
         blk:\n\
         osc wave=saw pitch=$pitch\n\
         ms.split\n\
         gain level=1.6\n\
         ms.merge\n\
         lr.split\n\
         swap\n\
         gain level=0.8\n\
         lr.merge\n\
         gain level=$amp\n\n\
         : blk pitch=C4 amp=0.2\n",
    );
    let wav = dir.path().join("splits.wav");
    let output = run(&[source.to_str().unwrap(), "-o", wav.to_str().unwrap()]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    assert!(hound::WavReader::open(&wav).unwrap().duration() > 0);
}

#[test]
fn inline_commands_and_piped_blocks_render_to_wav() {
    let dir = tempfile::tempdir().unwrap();
    let source = write_score(
        dir.path(),
        "inline.ln",
        "bpm=120 step=1b sr=8000 ch=2\n\
         &v: 4z\n\n\
         lead:\n\
         osc wave=saw pitch=$pitch | filter freq=900 | gain\n\n\
         @verb: tail=0.2s\n\
         reverb decay=0.3s mix=0.3 | gain level=0.6\n\n\
         : osc degree=0 root=D4 amp=&v | filter freq=1200 | gain >>@verb\n\n\
         : cutoff=700 amp=0.3 | osc pitch=C4 | filter freq=$cutoff | gain\n\n\
         : lead degree=0 root=D3 amp=0.2 | chorus level=0.2 | gain level=0.8\n",
    );
    let wav = dir.path().join("inline.wav");
    let output = run(&[source.to_str().unwrap(), "-o", wav.to_str().unwrap()]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    let reader = hound::WavReader::open(&wav).unwrap();
    assert_eq!(reader.spec().channels, 2);
    assert_eq!(reader.spec().sample_rate, 8000);
    assert!(reader.duration() > 0);
    let samples: Vec<i16> = reader.into_samples::<i16>().map(|s| s.unwrap()).collect();
    assert!(samples.iter().any(|&s| s != 0));
}

#[test]
fn unified_duration_forms_render_to_wav() {
    let dir = tempfile::tempdir().unwrap();
    // Four steps of `(1+2)/4b` = 0.75 beats = 0.375 s at 120 BPM, with a
    // shorter `3/16b` gate that does not extend the pattern.
    let source = write_score(
        dir.path(),
        "unified.ln",
        "bpm=120 step=(1+2)/4b sr=8000 ch=1\n&0: 0123\n: osc pitch=C4+&0 dur=3/16b amp=0.5\n",
    );
    let wav = dir.path().join("unified.wav");
    let output = run(&[source.to_str().unwrap(), "-o", wav.to_str().unwrap()]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));

    let reader = hound::WavReader::open(&wav).unwrap();
    assert_eq!(reader.spec().sample_rate, 8000);
    assert_eq!(reader.duration(), 12_000);
}

#[test]
fn unified_durations_render_across_dsp_sites() {
    let dir = tempfile::tempdir().unwrap();
    // Every duration site uses the unified grammar: `lfo period`, `slide dur`,
    // `env` attack/hold/decay/release, `bus tail`, and a mix-strip `tail`.
    let source = write_score(
        dir.path(),
        "unified_sites.ln",
        "bpm=120 step=1b sr=8000 ch=1\n~l: lfo shape=sine period=1/4b+1/8b sync=free\n~e: env attack=1/16b:exp hold=1/8b decay=3/8b:exp sustain=0.5 release=(1+1)/4b:lin\n\n@verb: tail=(1+1)/2s\ndelay time=50ms feedback=0.4 mix=0.6\n\nblk:\nosc wave=sine pitch=$pitch\ngain level=$amp\nbus tail=1/2b+250ms\nreverb decay=0.4s size=1 mix=1\nsend to=@verb level=0.5\n\n&0: 0123\n: blk pitch=C4+&0+~l dur=1/8b amp=~e*0.25\n",
    );
    let wav = dir.path().join("unified_sites.wav");
    let output = run(&[source.to_str().unwrap(), "-o", wav.to_str().unwrap()]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));

    let reader = hound::WavReader::open(&wav).unwrap();
    assert!(reader.duration() > 0);
    let samples: Vec<i16> = reader.into_samples::<i16>().map(|s| s.unwrap()).collect();
    assert!(samples.iter().any(|&s| s != 0));
}

#[test]
fn composer_ergonomics_features_render_together() {
    let dir = tempfile::tempdir().unwrap();
    // One score exercising barlines/`||`, sustain, array chords, a named mode,
    // `:in`/`:s` curves, `ramp`, `lfo sync=pattern`, a `%name:` block, and
    // `repeat`, followed by a Dattorro reverb and `osc freq=`.
    let source = write_score(
        dir.path(),
        "ergonomics.ln",
        "bpm=120 step=1b sr=8000 ch=2\n\
scale=dorian\n\
~rise: ramp dur=1/2b:in from=0 to=1 sync=pattern\n\
~wob: lfo shape=sine period=1/4b sync=pattern\n\
&prog: [C3,E3,G3 - - | Bb2,D3,F3 - -]\n\
&vel: [0.6 0.5 0.7 0.4 ||]\n\
\n\
%pad:\n\
: osc pitch=&prog dur=1/2b amp=&vel*0.12+~rise*0.05+~wob*0.01\n\
\n\
%beat:\n\
: osc wave=noise freq=7000 amp=0.04 dur=1/16b\n\
\n\
: %pad\n\
: %beat\n\
repeat 2\n\
\n\
verb:\n\
osc wave=saw pitch=$pitch\n\
reverb type=dattorro decay=1s size=1 mix=0.4 level=0.7\n\
\n\
: verb pitch=C4 amp=0.2\n",
    );
    let wav = dir.path().join("ergonomics.wav");
    let output = run(&[source.to_str().unwrap(), "-o", wav.to_str().unwrap()]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));

    let reader = hound::WavReader::open(&wav).unwrap();
    assert!(reader.duration() > 0);
    let samples: Vec<i16> = reader.into_samples::<i16>().map(|s| s.unwrap()).collect();
    assert!(samples.iter().any(|&s| s != 0));
}

#[test]
fn non_tty_render_emits_no_progress_bytes() {
    let dir = tempfile::tempdir().unwrap();
    // A score long enough to render many progress chunks.
    let source = write_score(
        dir.path(),
        "long.ln",
        "bpm=120 step=1/4b sr=44100\n\
         &m: 0123456701234567\n\
         : osc wave=saw pitch=C4+&m amp=0.3\n",
    );
    let wav = dir.path().join("long.wav");

    // `Command::output` pipes stderr, so it is not a TTY.
    let output = run(&[source.to_str().unwrap(), "-o", wav.to_str().unwrap()]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    assert!(wav.exists());

    let err = stderr(&output);
    assert!(!err.contains("Rendering"), "progress leaked to stderr: {err:?}");
    assert!(!err.contains('\x1b'), "ANSI bytes leaked to stderr: {err:?}");
}
