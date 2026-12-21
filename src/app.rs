//! Shared compile/render boundary and output dispatch.
//!
//! Both output modes load and render the complete score before touching the
//! destination or the audio device, then hand the validated render to exactly
//! one output path.

use std::path::Path;
use std::time::Duration;

use crate::cli;
use crate::error::{Error, Result};
use crate::eval::{Render, RenderOutcome};
use crate::playback::Player;
use crate::progress::{NeverShutdown, NoopProgressUi, ProgressUi, RenderProgress, Shutdown};
use crate::wav;

/// How long the playback loop blocks before rechecking progress and shutdown.
const PLAY_POLL: Duration = Duration::from_millis(50);

/// Load `input`, render it, and map source diagnostics onto the input path.
pub fn compile(input: &Path) -> Result<Render> {
    match compile_with_progress(input, &crate::progress::NoopRenderProgress, &NeverShutdown)? {
        RenderOutcome::Completed(render) => Ok(render),
        RenderOutcome::Cancelled => Err(Error::new("render cancelled")),
    }
}

/// Load `input` and render it, reporting progress and honoring cancellation.
pub fn compile_with_progress(
    input: &Path,
    progress: &dyn RenderProgress,
    shutdown: &dyn Shutdown,
) -> Result<RenderOutcome> {
    let source = std::fs::read_to_string(input)
        .map_err(|e| Error::new(format!("cannot read '{}': {}", input.display(), e)))?;

    crate::eval::render_with_progress(&source, progress, shutdown).map_err(|error| match error.line
    {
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

    dispatch(&invocation, &input, player, &NoopProgressUi, &NeverShutdown)
}

/// Like [`run`], but with an injectable progress UI and shutdown flag.
pub fn run_with_io(
    arguments: &[String],
    player: &dyn Player,
    progress_ui: &dyn ProgressUi,
    shutdown: &dyn Shutdown,
) -> Result<()> {
    let invocation = cli::parse(arguments)?;
    let input = cli::resolve_input(&invocation.input)?;

    if invocation.watch {
        return crate::watch::run_system_with_io(&input, player, progress_ui, shutdown);
    }

    dispatch(&invocation, &input, player, progress_ui, shutdown)
}

fn dispatch(
    invocation: &cli::Invocation,
    input: &Path,
    player: &dyn Player,
    progress_ui: &dyn ProgressUi,
    shutdown: &dyn Shutdown,
) -> Result<()> {
    match invocation.output {
        Some(ref output) => {
            let render_bar = progress_ui.start_render();
            let outcome = compile_with_progress(input, &*render_bar, shutdown)?;
            drop(render_bar);
            match outcome {
                RenderOutcome::Cancelled => Ok(()),
                RenderOutcome::Completed(render) => {
                    if shutdown.is_shutdown() {
                        return Ok(());
                    }
                    wav::write(output, &render)
                }
            }
        }
        None => {
            let render_bar = progress_ui.start_render();
            let outcome = compile_with_progress(input, &*render_bar, shutdown)?;
            drop(render_bar);
            let render = match outcome {
                RenderOutcome::Cancelled => return Ok(()),
                RenderOutcome::Completed(render) => render,
            };
            if shutdown.is_shutdown() {
                return Ok(());
            }

            let channels = render.channels.max(1) as usize;
            let total_frames = render.samples.len() / channels;
            let sample_rate = render.sample_rate;
            let mut session = player.start(render)?;
            let mut play_bar = progress_ui.start_playback(total_frames, sample_rate);
            loop {
                if shutdown.is_shutdown() {
                    session.cancel();
                    play_bar.clear();
                    return Ok(());
                }
                play_bar.update(session.progress());
                match session.wait(PLAY_POLL) {
                    Ok(true) => {
                        play_bar.clear();
                        return Ok(());
                    }
                    Ok(false) => {}
                    Err(error) => {
                        play_bar.clear();
                        return Err(error);
                    }
                }
            }
        }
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

        fn progress(&self) -> crate::playback::PlaybackProgress {
            crate::playback::PlaybackProgress {
                played_frames: 0,
                total_frames: 0,
                sample_rate: 0,
            }
        }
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
        let source = write_score(dir.path(), "song.ln", "ch=1 sr=8000\n: osc amp=0.5\n");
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
            "ch=1 sr=8000\n: osc amp=0.5\n/\n: osc amp=0.25\n",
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
        let source = write_score(dir.path(), "song.ln", "ch=1 sr=8000\n: osc amp=0.5\n");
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
        let source = write_score(dir.path(), "bad.ln", ": osc pitch=C4+&missing\n");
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

    // --- Progress UI and cancellation doubles -----------------------------

    #[derive(Default)]
    struct UiCounters {
        renders: std::sync::atomic::AtomicUsize,
        playbacks: std::sync::atomic::AtomicUsize,
        finishes: std::sync::atomic::AtomicUsize,
        updates: std::sync::atomic::AtomicUsize,
        clears: std::sync::atomic::AtomicUsize,
    }

    struct RecordingRender(std::sync::Arc<UiCounters>);

    impl crate::progress::RenderProgress for RecordingRender {
        fn set_total(&self, _total: u64) {}
        fn inc(&self, _delta: u64) {}
        fn finish(&self) {
            self.0.finishes.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    }

    struct RecordingBar(std::sync::Arc<UiCounters>);

    impl crate::progress::PlaybackBar for RecordingBar {
        fn update(&mut self, _progress: crate::playback::PlaybackProgress) {
            self.0.updates.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        fn clear(&mut self) {
            self.0.clears.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    }

    struct RecordingUi(std::sync::Arc<UiCounters>);

    impl RecordingUi {
        fn new() -> Self {
            Self(std::sync::Arc::new(UiCounters::default()))
        }
    }

    impl crate::progress::ProgressUi for RecordingUi {
        fn start_render(&self) -> Box<dyn crate::progress::RenderProgress> {
            self.0.renders.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Box::new(RecordingRender(std::sync::Arc::clone(&self.0)))
        }
        fn start_playback(
            &self,
            _total_frames: usize,
            _sample_rate: u32,
        ) -> Box<dyn crate::progress::PlaybackBar> {
            self.0.playbacks.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Box::new(RecordingBar(std::sync::Arc::clone(&self.0)))
        }
    }

    struct AlwaysShutdown;

    impl crate::progress::Shutdown for AlwaysShutdown {
        fn is_shutdown(&self) -> bool {
            true
        }
    }

    fn counts(ui: &RecordingUi) -> (usize, usize, usize, usize, usize) {
        use std::sync::atomic::Ordering::SeqCst;
        (
            ui.0.renders.load(SeqCst),
            ui.0.playbacks.load(SeqCst),
            ui.0.finishes.load(SeqCst),
            ui.0.updates.load(SeqCst),
            ui.0.clears.load(SeqCst),
        )
    }

    #[test]
    fn wav_mode_renders_but_never_starts_playback() {
        let dir = tempfile::tempdir().unwrap();
        let source = write_score(dir.path(), "song.ln", "ch=1 sr=8000\n: osc amp=0.5\n");
        let output = dir.path().join("out.wav");
        let ui = RecordingUi::new();

        run_with_io(
            &[
                source.to_string_lossy().into_owned(),
                "-o".to_string(),
                output.to_string_lossy().into_owned(),
            ],
            &FakePlayer::default(),
            &ui,
            &crate::progress::NeverShutdown,
        )
        .unwrap();

        let (renders, playbacks, finishes, _, _) = counts(&ui);
        assert_eq!(renders, 1);
        assert_eq!(playbacks, 0);
        assert_eq!(finishes, 1);
        assert!(output.exists());
    }

    #[test]
    fn direct_playback_updates_and_clears_the_bar() {
        let dir = tempfile::tempdir().unwrap();
        let source = write_score(dir.path(), "song.ln", "ch=1 sr=8000\n: osc amp=0.5\n");
        let ui = RecordingUi::new();

        run_with_io(
            &[source.to_string_lossy().into_owned()],
            &FakePlayer::default(),
            &ui,
            &crate::progress::NeverShutdown,
        )
        .unwrap();

        let (renders, playbacks, finishes, updates, clears) = counts(&ui);
        assert_eq!((renders, playbacks, finishes), (1, 1, 1));
        assert!(updates >= 1);
        assert!(clears >= 1);
    }

    #[test]
    fn shutdown_during_wav_render_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let source = write_score(dir.path(), "song.ln", "ch=1 sr=8000\n: osc amp=0.5\n");
        let output = dir.path().join("out.wav");

        run_with_io(
            &[
                source.to_string_lossy().into_owned(),
                "-o".to_string(),
                output.to_string_lossy().into_owned(),
            ],
            &FakePlayer::default(),
            &crate::progress::NoopProgressUi,
            &AlwaysShutdown,
        )
        .unwrap();

        assert!(!output.exists());
    }

    #[test]
    fn shutdown_during_direct_playback_starts_no_session() {
        let dir = tempfile::tempdir().unwrap();
        let source = write_score(dir.path(), "song.ln", "ch=1 sr=8000\n: osc amp=0.5\n");
        let player = FakePlayer::default();

        run_with_io(
            &[source.to_string_lossy().into_owned()],
            &player,
            &crate::progress::NoopProgressUi,
            &AlwaysShutdown,
        )
        .unwrap();

        assert!(player.played.lock().unwrap().is_none());
    }

    #[test]
    fn shutdown_mid_playback_cancels_session_and_clears_bar() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;

        struct FlagShutdown(Arc<AtomicBool>);
        impl crate::progress::Shutdown for FlagShutdown {
            fn is_shutdown(&self) -> bool {
                self.0.load(Ordering::SeqCst)
            }
        }

        struct TriggerSession {
            shutdown: Arc<AtomicBool>,
            cancelled: Arc<AtomicBool>,
        }
        impl PlaybackSession for TriggerSession {
            fn wait(&mut self, _timeout: Duration) -> Result<bool> {
                self.shutdown.store(true, Ordering::SeqCst);
                Ok(false)
            }
            fn cancel(&mut self) {
                self.cancelled.store(true, Ordering::SeqCst);
            }
            fn progress(&self) -> crate::playback::PlaybackProgress {
                crate::playback::PlaybackProgress {
                    played_frames: 100,
                    total_frames: 4000,
                    sample_rate: 8000,
                }
            }
        }

        struct TriggerPlayer {
            shutdown: Arc<AtomicBool>,
            cancelled: Arc<AtomicBool>,
        }
        impl Player for TriggerPlayer {
            fn start(&self, _render: Render) -> Result<Box<dyn PlaybackSession>> {
                Ok(Box::new(TriggerSession {
                    shutdown: Arc::clone(&self.shutdown),
                    cancelled: Arc::clone(&self.cancelled),
                }))
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let source = write_score(dir.path(), "song.ln", "ch=1 sr=8000\n: osc amp=0.5\n");
        let shutdown_flag = Arc::new(AtomicBool::new(false));
        let cancelled = Arc::new(AtomicBool::new(false));
        let player = TriggerPlayer {
            shutdown: Arc::clone(&shutdown_flag),
            cancelled: Arc::clone(&cancelled),
        };
        let ui = RecordingUi::new();

        run_with_io(
            &[source.to_string_lossy().into_owned()],
            &player,
            &ui,
            &FlagShutdown(shutdown_flag),
        )
        .unwrap();

        assert!(cancelled.load(Ordering::SeqCst));
        let (renders, playbacks, finishes, updates, clears) = counts(&ui);
        assert_eq!((renders, playbacks, finishes), (1, 1, 1));
        assert!(updates >= 1);
        assert!(clears >= 1);
    }
}
