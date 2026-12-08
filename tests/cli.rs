//! End-to-end tests that exercise the `ln` binary.

use std::path::Path;
use std::process::{Command, Output};

fn ln() -> Command {
    Command::new(env!("CARGO_BIN_EXE_ln"))
}

fn run(args: &[&str]) -> Output {
    ln().args(args).output().expect("failed to run ln")
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// The golden smoke test: compile `examples/first.ln` and check the resulting
/// WAV's metadata and a few platform-independent sample properties.
#[test]
fn golden_smoke_test() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("first.ln");
    std::fs::copy("examples/first.ln", &source).unwrap();

    let output = run(&[source.to_str().unwrap()]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));

    let wav = dir.path().join("first.wav");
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
fn extensionless_input_falls_back_to_ln() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("track.ln"),
        "bpm=120 step=1b\n: sine amp=0.5\n",
    )
    .unwrap();

    let input = dir.path().join("track");
    let output = run(&[input.to_str().unwrap()]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    assert!(dir.path().join("track.wav").exists());
    assert!(!dir.path().join("track.ln.wav").exists());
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
fn wrong_argument_count_is_an_error() {
    let output = run(&[]);
    assert!(!output.status.success());
    assert!(stderr(&output).contains("usage"));
}

#[test]
fn invalid_source_leaves_no_output() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("bad.ln");
    std::fs::write(&source, ": sine pitch=C4+$missing\n").unwrap();

    let output = run(&[source.to_str().unwrap()]);
    assert!(!output.status.success());
    assert!(stderr(&output).contains("bad.ln"));
    assert!(!dir.path().join("bad.wav").exists());
}

#[test]
fn failure_does_not_replace_an_existing_output() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("song.ln");
    std::fs::write(&source, "bpm=120 step=1b\n: sine amp=2\n").unwrap();
    let destination = dir.path().join("song.wav");
    std::fs::write(&destination, b"original").unwrap();

    let output = run(&[source.to_str().unwrap()]);
    assert!(!output.status.success());
    assert!(stderr(&output).contains("out of range"));
    assert_eq!(std::fs::read(&destination).unwrap(), b"original");
}

#[test]
fn success_replaces_an_existing_output() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("song.ln");
    std::fs::write(&source, "bpm=120 step=1b sr=8000\n: sine amp=0.5\n").unwrap();
    let destination = dir.path().join("song.wav");
    std::fs::write(&destination, b"original").unwrap();

    let output = run(&[source.to_str().unwrap()]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));

    let reader = hound::WavReader::open(&destination).unwrap();
    assert_eq!(reader.spec().sample_rate, 8000);
    assert_ne!(std::fs::read(&destination).unwrap(), b"original");
}

#[test]
fn mono_output_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("mono.ln");
    std::fs::write(&source, "ch=1 sr=8000\n: sine amp=0.5\n").unwrap();
    let output = run(&[source.to_str().unwrap()]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));

    let reader = hound::WavReader::open(dir.path().join("mono.wav")).unwrap();
    assert_eq!(reader.spec().channels, 1);
    assert_eq!(reader.duration(), 4000);
}

#[test]
fn output_path_keeps_directory() {
    let dir = tempfile::tempdir().unwrap();
    let nested = dir.path().join("nested");
    std::fs::create_dir(&nested).unwrap();
    let source = nested.join("song.ln");
    std::fs::write(&source, "bpm=120 step=1b sr=8000\n: sine amp=0.5\n").unwrap();

    let output = run(&[source.to_str().unwrap()]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    assert!(Path::new(&nested.join("song.wav")).exists());
}
