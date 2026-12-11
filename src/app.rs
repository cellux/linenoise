//! Shared compile/render boundary and output dispatch.
//!
//! Both output modes load and render the complete score before touching the
//! destination or the audio device, then hand the validated render to exactly
//! one output path.

use std::path::Path;

use crate::cli;
use crate::error::{Error, Result};
use crate::eval::Render;
use crate::playback::Player;
use crate::wav;

/// Load `input`, render it, and map source diagnostics onto the input path.
pub fn compile(input: &Path) -> Result<Render> {
    let source = std::fs::read_to_string(input)
        .map_err(|e| Error::new(format!("cannot read '{}': {}", input.display(), e)))?;

    crate::render(&source).map_err(|error| match error.line {
        Some(line) => Error::new(format!("{}:{}: {}", input.display(), line, error.message)),
        None => Error::new(format!("{}: {}", input.display(), error.message)),
    })
}

/// Parse `arguments`, render the input, and dispatch to WAV output, one-shot
/// playback, or watch mode.
///
/// `-o OUTPUTFILE` writes the exact path and never plays; omitting it plays the
/// render once through `player`; `-w`/`--watch` waits for a change before
/// compiling and playing, then recompiles and replays after later changes.
pub fn run(arguments: &[String], player: &dyn Player) -> Result<()> {
    let invocation = cli::parse(arguments)?;
    let input = cli::resolve_input(&invocation.input)?;

    if invocation.watch {
        return crate::watch::run_system(&input, player);
    }

    let render = compile(&input)?;

    match invocation.output {
        Some(output) => wav::write(&output, &render),
        None => player.play(render),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::playback::PlaybackSession;
    use std::sync::Mutex;
    use std::time::Duration;

    #[derive(Default)]
    struct FakePlayer {
        played: Mutex<Option<Render>>,
    }

    /// A session that reports completion immediately.
    struct DoneSession;

    impl PlaybackSession for DoneSession {
        fn wait(&mut self, _timeout: Duration) -> Result<bool> {
            Ok(true)
        }

        fn cancel(&mut self) {}
    }

    impl Player for FakePlayer {
        fn start(&self, render: Render) -> Result<Box<dyn PlaybackSession>> {
            *self.played.lock().unwrap() = Some(render);
            Ok(Box::new(DoneSession))
        }
    }

    fn write_score(dir: &Path, name: &str, source: &str) -> std::path::PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, source).unwrap();
        path
    }

    #[test]
    fn without_output_dispatches_to_playback() {
        let dir = tempfile::tempdir().unwrap();
        let source = write_score(dir.path(), "song.ln", "ch=1 sr=8000\n: sine amp=0.5\n");
        let player = FakePlayer::default();

        run(&[source.to_string_lossy().into_owned()], &player).unwrap();

        let played = player.played.lock().unwrap();
        let render = played.as_ref().expect("playback should receive the render");
        assert_eq!(render.channels, 1);
        assert_eq!(render.sample_rate, 8000);
        assert_eq!(render.samples.len(), 4000);
        assert!(!dir.path().join("song.wav").exists());
    }

    #[test]
    fn selection_is_dispatched_to_playback() {
        let dir = tempfile::tempdir().unwrap();
        // Only the pattern after `/` is played: a single 1-step pattern, not
        // the two-pattern score.
        let source = write_score(
            dir.path(),
            "song.ln",
            "ch=1 sr=8000\n: sine amp=0.5\n/\n: sine amp=0.25\n",
        );
        let player = FakePlayer::default();

        run(&[source.to_string_lossy().into_owned()], &player).unwrap();

        let played = player.played.lock().unwrap();
        let render = played.as_ref().expect("playback should receive the render");
        assert_eq!(render.channels, 1);
        assert_eq!(render.sample_rate, 8000);
        assert_eq!(render.samples.len(), 4000);
    }

    #[test]
    fn with_output_writes_and_does_not_play() {
        let dir = tempfile::tempdir().unwrap();
        let source = write_score(dir.path(), "song.ln", "ch=1 sr=8000\n: sine amp=0.5\n");
        let output = dir.path().join("exact-name.dat");
        let player = FakePlayer::default();

        run(
            &[
                source.to_string_lossy().into_owned(),
                "-o".to_string(),
                output.to_string_lossy().into_owned(),
            ],
            &player,
        )
        .unwrap();

        assert!(output.exists());
        assert!(player.played.lock().unwrap().is_none());
    }

    #[test]
    fn failed_render_reaches_neither_output() {
        let dir = tempfile::tempdir().unwrap();
        let source = write_score(dir.path(), "bad.ln", ": sine pitch=C4+&missing\n");
        let output = dir.path().join("out.wav");
        let player = FakePlayer::default();

        let result = run(
            &[
                "-o".to_string(),
                output.to_string_lossy().into_owned(),
                source.to_string_lossy().into_owned(),
            ],
            &player,
        );

        assert!(result.is_err());
        assert!(!output.exists());
        assert!(player.played.lock().unwrap().is_none());
    }
}
