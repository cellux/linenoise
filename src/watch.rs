//! Watch mode: wait for a score change, then compile and play it, recompiling
//! and replaying the resolved file whenever it changes.
//!
//! The control loop is deliberately split from the filesystem backend and the
//! playback backend so the whole orchestration can be exercised without audio
//! hardware or nondeterministic filesystem timing. [`run`] is the injectable
//! control loop; [`run_system`] wires it to the real `notify` watcher, a Ctrl-C
//! shutdown flag, and stderr.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use notify::Watcher;

use crate::app;
use crate::error::{Error, Result};
use crate::eval::RenderOutcome;
use crate::playback::{PlaybackSession, Player};
use crate::progress::{NoopProgressUi, ProgressUi};

pub use crate::progress::{NeverShutdown, Shutdown};

/// Fixed quiet period after the last relevant filesystem event.
pub const DEBOUNCE: Duration = Duration::from_millis(250);

/// How long the control loop blocks before it rechecks shutdown and completion.
const POLL: Duration = Duration::from_millis(50);

/// Timing knobs for the control loop. The production values are [`Default`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WatchOptions {
    /// Quiet period after the last relevant event before recompiling.
    pub debounce: Duration,
    /// Maximum time the loop blocks while waiting for events or completion.
    pub poll: Duration,
}

impl Default for WatchOptions {
    fn default() -> Self {
        Self {
            debounce: DEBOUNCE,
            poll: POLL,
        }
    }
}

/// A message from the filesystem watcher.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WatchMessage {
    /// A relevant create, modify, remove, or rename of the watched file.
    Change,
    /// A recoverable backend error; watching continues.
    Error(String),
    /// The backend event stream closed unexpectedly.
    Closed,
}

/// An injectable source of relevant file-change notifications.
pub trait EventSource {
    /// Wait up to `timeout` for the next message; `None` means the wait elapsed.
    fn next(&self, timeout: Duration) -> Option<WatchMessage>;
}

/// An injectable sink for non-fatal watch-mode diagnostics.
pub trait Reporter {
    /// Report one failed attempt without terminating the watch loop.
    fn report(&self, error: &Error);
}

/// Print non-fatal watch diagnostics to stderr with the `lnc:` prefix.
pub struct StderrReporter;

impl Reporter for StderrReporter {
    fn report(&self, error: &Error) {
        eprintln!("lnc: {}", error);
    }
}

/// A fixed-quiet-period debounce timer driven by explicit timestamps.
///
/// Recording an event (re)starts the quiet period; the timer is "due" once that
/// period has elapsed. It is pure so the coalescing rules can be tested without
/// sleeping.
#[derive(Debug, Clone)]
pub struct Debounce {
    quiet: Duration,
    deadline: Option<Instant>,
}

impl Debounce {
    /// Create a disarmed debounce timer with the given quiet period.
    pub fn new(quiet: Duration) -> Self {
        Self {
            quiet,
            deadline: None,
        }
    }

    /// Record a relevant event at `now`, (re)starting the quiet period.
    pub fn event(&mut self, now: Instant) {
        self.deadline = Some(now + self.quiet);
    }

    /// Whether a pending event is waiting for the quiet period to elapse.
    pub fn is_armed(&self) -> bool {
        self.deadline.is_some()
    }

    /// Time left before the quiet period elapses, saturating at zero.
    pub fn remaining(&self, now: Instant) -> Duration {
        self.deadline
            .map(|deadline| deadline.saturating_duration_since(now))
            .unwrap_or(Duration::ZERO)
    }

    /// Whether the quiet period has elapsed for a pending event.
    pub fn is_due(&self, now: Instant) -> bool {
        self.deadline
            .map(|deadline| now >= deadline)
            .unwrap_or(false)
    }

    /// Forget the pending event once it has been handled.
    pub fn clear(&mut self) {
        self.deadline = None;
    }
}

/// Watch the file and compile and play it after each change.
///
/// No playback is attempted at startup. The first relevant change stops any
/// current playback immediately, before the debounce; playable renders are
/// started after the quiet period, while invalid or unstartable renders leave
/// playback stopped. Later failures are reported but non-fatal.
pub fn run(
    input: &Path,
    player: &dyn Player,
    events: &dyn EventSource,
    shutdown: &dyn Shutdown,
    reporter: &dyn Reporter,
    options: &WatchOptions,
) -> Result<()> {
    run_with_progress(
        input,
        player,
        events,
        shutdown,
        reporter,
        &NoopProgressUi,
        options,
    )
}

/// Watch the file, displaying rendering/playback progress, and honoring
/// cancellation.
pub fn run_with_progress(
    input: &Path,
    player: &dyn Player,
    events: &dyn EventSource,
    shutdown: &dyn Shutdown,
    reporter: &dyn Reporter,
    progress_ui: &dyn ProgressUi,
    options: &WatchOptions,
) -> Result<()> {
    let mut debounce = Debounce::new(options.debounce);
    let mut session: Option<Box<dyn PlaybackSession>> = None;
    let mut play_bar: Option<Box<dyn crate::progress::PlaybackBar>> = None;

    loop {
        if shutdown.is_shutdown() {
            stop(&mut session);
            clear_bar(&mut play_bar);
            return Ok(());
        }

        reap(&mut session, &mut play_bar, reporter);
        if let Some(active) = session.as_ref() {
            let progress = active.progress();
            if let Some(bar) = play_bar.as_mut() {
                bar.update(progress);
            }
        }

        let timeout = if debounce.is_armed() {
            debounce.remaining(Instant::now()).min(options.poll)
        } else {
            options.poll
        };

        match events.next(timeout) {
            None => {
                if debounce.is_due(Instant::now()) {
                    attempt(
                        input,
                        player,
                        reporter,
                        &mut session,
                        &mut play_bar,
                        progress_ui,
                        shutdown,
                    );
                    debounce.clear();
                }
            }
            Some(WatchMessage::Change) => {
                // The immediate silence is the auditory cue that a change was
                // detected; the recompilation waits for the quiet period.
                stop(&mut session);
                clear_bar(&mut play_bar);
                debounce.event(Instant::now());
            }
            Some(WatchMessage::Error(message)) => {
                let error = Error::new(message);
                match play_bar.as_mut() {
                    Some(bar) => bar.suspend(&mut || reporter.report(&error)),
                    None => reporter.report(&error),
                }
            }
            Some(WatchMessage::Closed) => {
                stop(&mut session);
                clear_bar(&mut play_bar);
                return Err(Error::new("file watcher stopped unexpectedly"));
            }
        }
    }
}

/// Wire watch mode to the real watcher, Ctrl-C handler, and stderr.
pub fn run_system(input: &Path, player: &dyn Player) -> Result<()> {
    let shutdown = SignalShutdown::install()?;
    run_system_with_io(input, player, &crate::progress::TerminalProgressUi::stderr(), &shutdown)
}

/// Wire watch mode to the real watcher with an injectable progress UI and
/// shutdown flag.
pub fn run_system_with_io(
    input: &Path,
    player: &dyn Player,
    progress_ui: &dyn ProgressUi,
    shutdown: &dyn Shutdown,
) -> Result<()> {
    let watcher = NotifyWatcher::new(input)?;
    run_with_progress(
        input,
        player,
        &watcher,
        shutdown,
        &StderrReporter,
        progress_ui,
        &WatchOptions::default(),
    )
}

/// Clear and drop any active playback bar.
fn clear_bar(play_bar: &mut Option<Box<dyn crate::progress::PlaybackBar>>) {
    if let Some(mut bar) = play_bar.take() {
        bar.clear();
    }
}

/// Report a finished or failed session and drop it, clearing its bar first.
fn reap(
    session: &mut Option<Box<dyn PlaybackSession>>,
    play_bar: &mut Option<Box<dyn crate::progress::PlaybackBar>>,
    reporter: &dyn Reporter,
) {
    if let Some(active) = session.as_mut() {
        match active.wait(Duration::ZERO) {
            Ok(true) => {
                *session = None;
                clear_bar(play_bar);
            }
            Ok(false) => {}
            Err(error) => {
                *session = None;
                clear_bar(play_bar);
                reporter.report(&error);
            }
        }
    }
}

/// Cancel and join any active session, leaving playback stopped.
fn stop(session: &mut Option<Box<dyn PlaybackSession>>) {
    if let Some(mut active) = session.take() {
        active.cancel();
    }
}

/// Compile the current file and start playback, replacing `session`.
///
/// Every failure is reported and leaves playback stopped; none of them
/// terminates the watch loop.
#[allow(clippy::too_many_arguments)]
fn attempt(
    input: &Path,
    player: &dyn Player,
    reporter: &dyn Reporter,
    session: &mut Option<Box<dyn PlaybackSession>>,
    play_bar: &mut Option<Box<dyn crate::progress::PlaybackBar>>,
    progress_ui: &dyn ProgressUi,
    shutdown: &dyn Shutdown,
) {
    clear_bar(play_bar);
    let render_bar = progress_ui.start_render();
    let result = app::compile_with_progress(input, &*render_bar, shutdown);
    drop(render_bar);
    match result {
        Ok(RenderOutcome::Completed(render)) => {
            let channels = render.channels.max(1) as usize;
            let total_frames = render.samples.len() / channels;
            let sample_rate = render.sample_rate;
            match player.start(render) {
                Ok(active) => {
                    *session = Some(active);
                    *play_bar = Some(progress_ui.start_playback(total_frames, sample_rate));
                }
                Err(error) => {
                    reporter.report(&error);
                    *session = None;
                }
            }
        }
        Ok(RenderOutcome::Cancelled) => {
            *session = None;
        }
        Err(error) => {
            reporter.report(&error);
            *session = None;
        }
    }
}

/// The resolved file the watcher cares about.
#[derive(Debug, Clone)]
struct WatchTarget {
    /// Directory watched non-recursively (absolute when the file exists).
    directory: PathBuf,
    /// The file's name as supplied, used for removal events.
    name: std::ffi::OsString,
    /// Canonical resolved path, when available.
    canonical: Option<PathBuf>,
}

impl WatchTarget {
    fn new(input: &Path) -> Result<Self> {
        let canonical = std::fs::canonicalize(input).ok();
        let directory = match &canonical {
            Some(path) => path.parent().map(Path::to_path_buf),
            None => input
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .map(Path::to_path_buf),
        }
        .ok_or_else(|| {
            Error::new(format!(
                "cannot watch '{}': no parent directory",
                input.display()
            ))
        })?;
        let name = input
            .file_name()
            .ok_or_else(|| Error::new(format!("cannot watch '{}': no file name", input.display())))?
            .to_os_string();
        Ok(Self {
            directory,
            name,
            canonical,
        })
    }

    /// Whether `path` refers to the watched file.
    fn matches(&self, path: &Path) -> bool {
        if let (Some(canonical), Ok(event)) = (&self.canonical, std::fs::canonicalize(path)) {
            if *canonical == event {
                return true;
            }
        }
        path.parent() == Some(self.directory.as_path())
            && path.file_name() == Some(self.name.as_os_str())
    }

    /// Whether a backend event is a relevant change to the watched file.
    fn relevant(&self, kind: &notify::EventKind, paths: &[PathBuf]) -> bool {
        let kind_relevant = matches!(
            kind,
            notify::EventKind::Create(_)
                | notify::EventKind::Modify(_)
                | notify::EventKind::Remove(_)
        );
        kind_relevant && paths.iter().any(|path| self.matches(path))
    }
}

/// A `notify`-backed watcher of the resolved score file's parent directory.
pub struct NotifyWatcher {
    target: WatchTarget,
    // Held so the backend keeps delivering events for the lifetime of the struct.
    _watcher: notify::RecommendedWatcher,
    receiver: Receiver<notify::Result<notify::Event>>,
}

impl NotifyWatcher {
    /// Start watching the parent directory of `input`.
    ///
    /// Setup failures are fatal: they are returned so watch mode never starts
    /// without a functioning watcher.
    pub fn new(input: &Path) -> Result<Self> {
        let target = WatchTarget::new(input)?;
        let (sender, receiver) = mpsc::channel();
        let mut watcher = notify::recommended_watcher(move |event| {
            let _ = sender.send(event);
        })
        .map_err(|error| Error::new(format!("cannot create file watcher: {}", error)))?;
        watcher
            .watch(&target.directory, notify::RecursiveMode::NonRecursive)
            .map_err(|error| {
                Error::new(format!(
                    "cannot watch '{}': {}",
                    target.directory.display(),
                    error
                ))
            })?;
        Ok(Self {
            target,
            _watcher: watcher,
            receiver,
        })
    }
}

impl EventSource for NotifyWatcher {
    fn next(&self, timeout: Duration) -> Option<WatchMessage> {
        let deadline = Instant::now() + timeout;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            match self.receiver.recv_timeout(remaining) {
                Err(RecvTimeoutError::Timeout) => return None,
                Err(RecvTimeoutError::Disconnected) => return Some(WatchMessage::Closed),
                Ok(Err(error)) => return Some(WatchMessage::Error(error.to_string())),
                Ok(Ok(event)) => {
                    if self.target.relevant(&event.kind, &event.paths) {
                        return Some(WatchMessage::Change);
                    }
                }
            }
        }
    }
}

/// A Ctrl-C driven shutdown flag, installed once for the process.
pub struct SignalShutdown {
    flag: Arc<AtomicBool>,
}

impl SignalShutdown {
    /// Install the SIGINT handler and return a handle to its flag.
    pub fn install() -> Result<Self> {
        let flag = Arc::new(AtomicBool::new(false));
        let handler_flag = Arc::clone(&flag);
        ctrlc::set_handler(move || {
            handler_flag.store(true, Ordering::SeqCst);
        })
        .map_err(|error| Error::new(format!("cannot install Ctrl-C handler: {}", error)))?;
        Ok(Self { flag })
    }
}

impl Shutdown for SignalShutdown {
    fn is_shutdown(&self) -> bool {
        self.flag.load(Ordering::SeqCst)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use std::sync::Mutex;

    // --- Pure debounce and event-filter tests -----------------------------

    #[test]
    fn debounce_is_due_only_after_the_quiet_period() {
        let start = Instant::now();
        let mut debounce = Debounce::new(Duration::from_millis(250));
        assert!(!debounce.is_armed());
        assert!(!debounce.is_due(start));

        debounce.event(start);
        assert!(debounce.is_armed());
        assert_eq!(
            debounce.remaining(start + Duration::from_millis(100)),
            Duration::from_millis(150)
        );
        assert!(!debounce.is_due(start + Duration::from_millis(249)));
        assert!(debounce.is_due(start + Duration::from_millis(250)));

        debounce.clear();
        assert!(!debounce.is_armed());
        assert!(!debounce.is_due(start + Duration::from_millis(500)));
    }

    #[test]
    fn debounce_bursts_reset_the_quiet_period() {
        let start = Instant::now();
        let mut debounce = Debounce::new(Duration::from_millis(250));
        debounce.event(start);
        debounce.event(start + Duration::from_millis(200));
        // The later event moved the deadline; the original 250 ms is not enough.
        assert!(!debounce.is_due(start + Duration::from_millis(300)));
        assert!(debounce.is_due(start + Duration::from_millis(450)));
    }

    fn target(dir: &Path, name: &str) -> WatchTarget {
        let path = dir.join(name);
        WatchTarget::new(&path).unwrap()
    }

    #[test]
    fn filters_unrelated_paths_and_irrelevant_kinds() {
        use notify::event::{AccessKind, CreateKind, DataChange, ModifyKind, RemoveKind};
        use notify::EventKind;

        let dir = tempfile::tempdir().unwrap();
        let watched = target(dir.path(), "song.ln");
        let other = dir.path().join("other.ln");
        let watched_path = dir.path().join("song.ln");

        assert!(watched.relevant(
            &EventKind::Modify(ModifyKind::Data(DataChange::Any)),
            std::slice::from_ref(&watched_path)
        ));
        assert!(watched.relevant(
            &EventKind::Create(CreateKind::File),
            std::slice::from_ref(&watched_path)
        ));
        assert!(watched.relevant(
            &EventKind::Remove(RemoveKind::File),
            std::slice::from_ref(&watched_path)
        ));
        assert!(watched.relevant(
            &EventKind::Modify(ModifyKind::Name(notify::event::RenameMode::Any)),
            std::slice::from_ref(&watched_path)
        ));

        // Another file in the same directory is ignored.
        assert!(!watched.relevant(
            &EventKind::Modify(ModifyKind::Data(DataChange::Any)),
            &[other]
        ));
        // A non-mutating access event is ignored even for the watched file.
        assert!(!watched.relevant(&EventKind::Access(AccessKind::Read), &[watched_path]));
        // Events with no paths are ignored.
        assert!(!watched.relevant(&EventKind::Modify(ModifyKind::Data(DataChange::Any)), &[]));
    }

    // --- Injectable watch-loop boundaries --------------------------------

    #[derive(Default)]
    struct FakePlayer {
        started: Mutex<Vec<Render>>,
        sessions: Mutex<Vec<Arc<Mutex<SessionState>>>>,
        fail_start: Mutex<bool>,
    }

    #[derive(Default)]
    struct SessionState {
        stopped: bool,
        cancelled: bool,
        error: Option<String>,
    }

    struct FakeSession {
        shared: Arc<Mutex<SessionState>>,
    }

    impl PlaybackSession for FakeSession {
        fn wait(&mut self, _timeout: Duration) -> Result<bool> {
            let state = self.shared.lock().unwrap();
            match &state.error {
                Some(error) => Err(Error::new(error.clone())),
                None => Ok(state.stopped),
            }
        }

        fn cancel(&mut self) {
            let mut state = self.shared.lock().unwrap();
            state.cancelled = true;
            state.stopped = true;
        }

        fn progress(&self) -> crate::playback::PlaybackProgress {
            crate::playback::PlaybackProgress {
                played_frames: 0,
                total_frames: 0,
                sample_rate: 0,
            }
        }
    }

    impl FakePlayer {
        fn new() -> Self {
            Self::default()
        }

        fn start_count(&self) -> usize {
            self.started.lock().unwrap().len()
        }

        fn session(&self, index: usize) -> Arc<Mutex<SessionState>> {
            self.sessions.lock().unwrap()[index].clone()
        }

        fn last_session(&self) -> Arc<Mutex<SessionState>> {
            let sessions = self.sessions.lock().unwrap();
            sessions.last().expect("no session started").clone()
        }

        fn fail_start(&self, fail: bool) {
            *self.fail_start.lock().unwrap() = fail;
        }
    }

    impl Player for FakePlayer {
        fn start(&self, render: Render) -> Result<Box<dyn PlaybackSession>> {
            if *self.fail_start.lock().unwrap() {
                return Err(Error::new("cannot start playback"));
            }
            self.started.lock().unwrap().push(render);
            let shared = Arc::new(Mutex::new(SessionState::default()));
            self.sessions.lock().unwrap().push(Arc::clone(&shared));
            Ok(Box::new(FakeSession { shared }))
        }
    }

    struct FakeEvents {
        receiver: Mutex<Receiver<WatchMessage>>,
    }

    impl FakeEvents {
        fn new() -> (Self, mpsc::Sender<WatchMessage>) {
            let (sender, receiver) = mpsc::channel();
            (
                Self {
                    receiver: Mutex::new(receiver),
                },
                sender,
            )
        }
    }

    impl EventSource for FakeEvents {
        fn next(&self, timeout: Duration) -> Option<WatchMessage> {
            self.receiver.lock().unwrap().recv_timeout(timeout).ok()
        }
    }

    #[derive(Default)]
    struct ManualShutdown(Arc<AtomicBool>);

    impl ManualShutdown {
        fn trigger(&self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    impl Shutdown for ManualShutdown {
        fn is_shutdown(&self) -> bool {
            self.0.load(Ordering::SeqCst)
        }
    }

    #[derive(Default)]
    struct CollectReporter {
        errors: Mutex<Vec<String>>,
    }

    impl CollectReporter {
        fn errors(&self) -> Vec<String> {
            self.errors.lock().unwrap().clone()
        }
    }

    impl Reporter for CollectReporter {
        fn report(&self, error: &Error) {
            self.errors.lock().unwrap().push(error.to_string());
        }
    }

    use crate::eval::Render;

    fn write_score(path: &Path, source: &str) {
        std::fs::write(path, source).unwrap();
    }

    fn valid_score() -> &'static str {
        "ch=1 sr=8000\n: osc amp=0.5\n"
    }

    fn options(debounce_ms: u64) -> WatchOptions {
        WatchOptions {
            debounce: Duration::from_millis(debounce_ms),
            poll: Duration::from_millis(2),
        }
    }

    /// Spin until `condition` holds, failing the test if it never does.
    fn wait_until(mut condition: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !condition() {
            assert!(Instant::now() < deadline, "condition was never met");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn trigger_change(sender: &mpsc::Sender<WatchMessage>, player: &FakePlayer) {
        sender.send(WatchMessage::Change).unwrap();
        wait_until(|| player.start_count() == 1);
    }

    #[test]
    fn initial_render_waits_for_first_change() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("song.ln");
        write_score(&path, valid_score());
        let player = FakePlayer::new();
        let (events, sender) = FakeEvents::new();
        let shutdown = ManualShutdown::default();
        let reporter = CollectReporter::default();
        let options = options(20);

        std::thread::scope(|scope| {
            let handle =
                scope.spawn(|| run(&path, &player, &events, &shutdown, &reporter, &options));
            std::thread::sleep(Duration::from_millis(50));
            assert_eq!(player.start_count(), 0);
            trigger_change(&sender, &player);
            shutdown.trigger();
            let result = handle.join().unwrap();
            assert!(result.is_ok());
        });
        assert!(reporter.errors().is_empty());
    }

    #[test]
    fn first_change_stops_playback_before_debounce_then_replays() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("song.ln");
        write_score(&path, valid_score());
        let player = FakePlayer::new();
        let (events, sender) = FakeEvents::new();
        let shutdown = ManualShutdown::default();
        let reporter = CollectReporter::default();
        let options = options(200);

        std::thread::scope(|scope| {
            let handle =
                scope.spawn(|| run(&path, &player, &events, &shutdown, &reporter, &options));
            trigger_change(&sender, &player);
            let first = player.session(0);

            sender.send(WatchMessage::Change).unwrap();
            wait_until(|| first.lock().unwrap().cancelled);
            // Playback stopped immediately; no replacement before the quiet period.
            assert_eq!(player.start_count(), 1);

            wait_until(|| player.start_count() == 2);
            shutdown.trigger();
            assert!(handle.join().unwrap().is_ok());
        });
    }

    #[test]
    fn burst_of_changes_coalesces_into_one_replacement() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("song.ln");
        write_score(&path, valid_score());
        let player = FakePlayer::new();
        let (events, sender) = FakeEvents::new();
        let shutdown = ManualShutdown::default();
        let reporter = CollectReporter::default();
        let options = options(60);

        std::thread::scope(|scope| {
            let handle =
                scope.spawn(|| run(&path, &player, &events, &shutdown, &reporter, &options));
            trigger_change(&sender, &player);

            for _ in 0..5 {
                sender.send(WatchMessage::Change).unwrap();
                std::thread::sleep(Duration::from_millis(5));
            }
            wait_until(|| player.start_count() == 2);
            // No further replacement after the single debounced recompile.
            std::thread::sleep(Duration::from_millis(150));
            assert_eq!(player.start_count(), 2);

            shutdown.trigger();
            assert!(handle.join().unwrap().is_ok());
        });
    }

    #[test]
    fn invalid_edit_leaves_playback_stopped_then_valid_correction_replays() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("song.ln");
        write_score(&path, valid_score());
        let player = FakePlayer::new();
        let (events, sender) = FakeEvents::new();
        let shutdown = ManualShutdown::default();
        let reporter = CollectReporter::default();
        let options = options(20);

        std::thread::scope(|scope| {
            let handle =
                scope.spawn(|| run(&path, &player, &events, &shutdown, &reporter, &options));
            trigger_change(&sender, &player);
            let first = player.session(0);

            write_score(&path, ": osc pitch=C4+&missing\n");
            sender.send(WatchMessage::Change).unwrap();
            wait_until(|| !reporter.errors().is_empty());
            assert!(first.lock().unwrap().cancelled);
            assert_eq!(player.start_count(), 1);

            write_score(&path, valid_score());
            sender.send(WatchMessage::Change).unwrap();
            wait_until(|| player.start_count() == 2);

            shutdown.trigger();
            assert!(handle.join().unwrap().is_ok());
        });
    }

    #[test]
    fn removal_is_non_fatal_and_reappearance_replays() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("song.ln");
        write_score(&path, valid_score());
        let player = FakePlayer::new();
        let (events, sender) = FakeEvents::new();
        let shutdown = ManualShutdown::default();
        let reporter = CollectReporter::default();
        let options = options(20);

        std::thread::scope(|scope| {
            let handle =
                scope.spawn(|| run(&path, &player, &events, &shutdown, &reporter, &options));
            trigger_change(&sender, &player);

            std::fs::remove_file(&path).unwrap();
            sender.send(WatchMessage::Change).unwrap();
            wait_until(|| !reporter.errors().is_empty());
            assert_eq!(player.start_count(), 1);

            write_score(&path, valid_score());
            sender.send(WatchMessage::Change).unwrap();
            wait_until(|| player.start_count() == 2);

            shutdown.trigger();
            assert!(handle.join().unwrap().is_ok());
        });
    }

    #[test]
    fn replacement_start_failure_leaves_playback_stopped() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("song.ln");
        write_score(&path, valid_score());
        let player = FakePlayer::new();
        let (events, sender) = FakeEvents::new();
        let shutdown = ManualShutdown::default();
        let reporter = CollectReporter::default();
        let options = options(20);

        std::thread::scope(|scope| {
            let handle =
                scope.spawn(|| run(&path, &player, &events, &shutdown, &reporter, &options));
            trigger_change(&sender, &player);
            let first = player.session(0);

            player.fail_start(true);
            sender.send(WatchMessage::Change).unwrap();
            wait_until(|| !reporter.errors().is_empty());
            assert!(first.lock().unwrap().cancelled);
            assert_eq!(player.start_count(), 1);

            // Recovery: a later valid change plays again.
            player.fail_start(false);
            sender.send(WatchMessage::Change).unwrap();
            wait_until(|| player.start_count() == 2);

            shutdown.trigger();
            assert!(handle.join().unwrap().is_ok());
        });
    }

    #[test]
    fn playback_error_is_reported_and_watch_continues() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("song.ln");
        write_score(&path, valid_score());
        let player = FakePlayer::new();
        let (events, sender) = FakeEvents::new();
        let shutdown = ManualShutdown::default();
        let reporter = CollectReporter::default();
        let options = options(20);

        std::thread::scope(|scope| {
            let handle =
                scope.spawn(|| run(&path, &player, &events, &shutdown, &reporter, &options));
            trigger_change(&sender, &player);
            player.last_session().lock().unwrap().error = Some("boom".to_string());

            wait_until(|| !reporter.errors().is_empty());
            assert!(reporter.errors()[0].contains("boom"));

            // Watch mode survives the failure and can play the next render.
            sender.send(WatchMessage::Change).unwrap();
            wait_until(|| player.start_count() == 2);

            shutdown.trigger();
            assert!(handle.join().unwrap().is_ok());
        });
    }

    #[test]
    fn shutdown_cancels_the_active_session_and_returns() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("song.ln");
        write_score(&path, valid_score());
        let player = FakePlayer::new();
        let (events, sender) = FakeEvents::new();
        let shutdown = ManualShutdown::default();
        let reporter = CollectReporter::default();
        let options = options(20);

        std::thread::scope(|scope| {
            let handle =
                scope.spawn(|| run(&path, &player, &events, &shutdown, &reporter, &options));
            trigger_change(&sender, &player);
            let first = player.session(0);

            shutdown.trigger();
            assert!(handle.join().unwrap().is_ok());
            assert!(first.lock().unwrap().cancelled);
        });
    }

    #[test]
    fn watcher_errors_are_reported_and_watching_continues() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("song.ln");
        write_score(&path, valid_score());
        let player = FakePlayer::new();
        let (events, sender) = FakeEvents::new();
        let shutdown = ManualShutdown::default();
        let reporter = CollectReporter::default();
        let options = options(20);

        std::thread::scope(|scope| {
            let handle =
                scope.spawn(|| run(&path, &player, &events, &shutdown, &reporter, &options));
            trigger_change(&sender, &player);

            sender
                .send(WatchMessage::Error("inotify hiccup".to_string()))
                .unwrap();
            wait_until(|| !reporter.errors().is_empty());

            // A later change still replaces playback.
            sender.send(WatchMessage::Change).unwrap();
            wait_until(|| player.start_count() == 2);

            shutdown.trigger();
            assert!(handle.join().unwrap().is_ok());
        });
    }

    #[test]
    fn closed_event_stream_is_fatal() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("song.ln");
        write_score(&path, valid_score());
        let player = FakePlayer::new();
        let (events, sender) = FakeEvents::new();
        let shutdown = ManualShutdown::default();
        let reporter = CollectReporter::default();
        let options = options(20);

        let result = std::thread::scope(|scope| {
            let handle =
                scope.spawn(|| run(&path, &player, &events, &shutdown, &reporter, &options));
            trigger_change(&sender, &player);
            sender.send(WatchMessage::Closed).unwrap();
            handle.join().unwrap()
        });
        assert!(result.is_err());
    }

    // --- Progress-bar lifecycle ------------------------------------------

    #[derive(Default)]
    struct UiCounters {
        renders: AtomicUsize,
        render_finishes: AtomicUsize,
        render_drops: AtomicUsize,
        playbacks: AtomicUsize,
        clears: AtomicUsize,
        suspends: AtomicUsize,
        events: Mutex<Vec<&'static str>>,
        trigger_on_set_total: Mutex<Option<Arc<AtomicBool>>>,
    }

    struct WatchRenderBar(Arc<UiCounters>);

    impl crate::progress::RenderProgress for WatchRenderBar {
        fn set_total(&self, _total: u64) {
            if let Some(flag) = self.0.trigger_on_set_total.lock().unwrap().as_ref() {
                flag.store(true, Ordering::SeqCst);
            }
        }
        fn inc(&self, _delta: u64) {}
        fn finish(&self) {
            self.0.render_finishes.fetch_add(1, Ordering::SeqCst);
            self.0.events.lock().unwrap().push("render_finish");
        }
    }

    impl Drop for WatchRenderBar {
        fn drop(&mut self) {
            self.0.render_drops.fetch_add(1, Ordering::SeqCst);
            self.0.events.lock().unwrap().push("render_drop");
        }
    }

    struct WatchBar(Arc<UiCounters>);

    impl crate::progress::PlaybackBar for WatchBar {
        fn update(&mut self, _progress: crate::playback::PlaybackProgress) {}
        fn suspend(&mut self, f: &mut dyn FnMut()) {
            self.0.suspends.fetch_add(1, Ordering::SeqCst);
            self.0.events.lock().unwrap().push("bar_suspend");
            f();
        }
        fn clear(&mut self) {
            self.0.clears.fetch_add(1, Ordering::SeqCst);
            self.0.events.lock().unwrap().push("bar_clear");
        }
    }

    struct WatchUi(Arc<UiCounters>);

    impl WatchUi {
        fn new() -> Self {
            Self(Arc::new(UiCounters::default()))
        }
    }

    impl crate::progress::ProgressUi for WatchUi {
        fn start_render(&self) -> Box<dyn crate::progress::RenderProgress> {
            self.0.renders.fetch_add(1, Ordering::SeqCst);
            Box::new(WatchRenderBar(Arc::clone(&self.0)))
        }
        fn start_playback(
            &self,
            _total_frames: usize,
            _sample_rate: u32,
        ) -> Box<dyn crate::progress::PlaybackBar> {
            self.0.playbacks.fetch_add(1, Ordering::SeqCst);
            Box::new(WatchBar(Arc::clone(&self.0)))
        }
    }

    struct OrderingReporter {
        events: Arc<UiCounters>,
        errors: Mutex<Vec<String>>,
    }

    impl Reporter for OrderingReporter {
        fn report(&self, error: &Error) {
            self.events.events.lock().unwrap().push("report");
            self.errors.lock().unwrap().push(error.to_string());
        }
    }

    #[test]
    fn bars_are_idle_then_follow_playback_and_clear_on_shutdown() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("song.ln");
        write_score(&path, valid_score());
        let player = FakePlayer::new();
        let (events, sender) = FakeEvents::new();
        let shutdown = ManualShutdown::default();
        let reporter = CollectReporter::default();
        let ui = WatchUi::new();
        let options = options(20);
        let counters = Arc::clone(&ui.0);

        std::thread::scope(|scope| {
            let handle = scope.spawn(|| {
                run_with_progress(
                    &path,
                    &player,
                    &events,
                    &shutdown,
                    &reporter,
                    &ui,
                    &options,
                )
            });
            std::thread::sleep(Duration::from_millis(50));
            // Idle startup shows nothing.
            assert_eq!(counters.renders.load(Ordering::SeqCst), 0);
            assert_eq!(counters.playbacks.load(Ordering::SeqCst), 0);

            trigger_change(&sender, &player);
            wait_until(|| counters.playbacks.load(Ordering::SeqCst) == 1);
            assert_eq!(counters.renders.load(Ordering::SeqCst), 1);

            let clears_before = counters.clears.load(Ordering::SeqCst);
            sender.send(WatchMessage::Change).unwrap();
            wait_until(|| counters.clears.load(Ordering::SeqCst) > clears_before);
            wait_until(|| counters.renders.load(Ordering::SeqCst) == 2);
            wait_until(|| counters.playbacks.load(Ordering::SeqCst) == 2);

            shutdown.trigger();
            assert!(handle.join().unwrap().is_ok());
            assert!(counters.clears.load(Ordering::SeqCst) >= 2);
        });
    }

    #[test]
    fn shutdown_during_render_returns_without_error_or_finish() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("song.ln");
        write_score(&path, valid_score());
        let player = FakePlayer::new();
        let (events, sender) = FakeEvents::new();
        let shutdown = ManualShutdown::default();
        let reporter = CollectReporter::default();
        let ui = WatchUi::new();
        *ui.0.trigger_on_set_total.lock().unwrap() = Some(Arc::clone(&shutdown.0));
        let counters = Arc::clone(&ui.0);
        let options = options(20);

        std::thread::scope(|scope| {
            let handle = scope.spawn(|| {
                run_with_progress(
                    &path,
                    &player,
                    &events,
                    &shutdown,
                    &reporter,
                    &ui,
                    &options,
                )
            });
            sender.send(WatchMessage::Change).unwrap();
            assert!(handle.join().unwrap().is_ok());
        });
        assert_eq!(counters.renders.load(Ordering::SeqCst), 1);
        assert_eq!(counters.render_finishes.load(Ordering::SeqCst), 0);
        assert_eq!(counters.render_drops.load(Ordering::SeqCst), 1);
        assert_eq!(counters.playbacks.load(Ordering::SeqCst), 0);
        assert!(reporter.errors().is_empty());
    }

    #[test]
    fn compile_error_drops_render_bar_without_finish_before_reporting() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("song.ln");
        write_score(&path, ": osc pitch=C4+&missing\n");
        let player = FakePlayer::new();
        let (events, sender) = FakeEvents::new();
        let shutdown = ManualShutdown::default();
        let ui = WatchUi::new();
        let counters = Arc::clone(&ui.0);
        let reporter = OrderingReporter {
            events: Arc::clone(&counters),
            errors: Mutex::new(Vec::new()),
        };
        let options = options(20);

        std::thread::scope(|scope| {
            let handle = scope.spawn(|| {
                run_with_progress(
                    &path,
                    &player,
                    &events,
                    &shutdown,
                    &reporter,
                    &ui,
                    &options,
                )
            });
            sender.send(WatchMessage::Change).unwrap();
            wait_until(|| !reporter.errors.lock().unwrap().is_empty());
            shutdown.trigger();
            assert!(handle.join().unwrap().is_ok());
        });

        assert_eq!(counters.render_finishes.load(Ordering::SeqCst), 0);
        assert_eq!(counters.render_drops.load(Ordering::SeqCst), 1);
        let log = counters.events.lock().unwrap().clone();
        assert_eq!(log, vec!["render_drop", "report"]);
    }

    #[test]
    fn watcher_error_suspends_bar_and_playback_error_clears_before_reporting() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("song.ln");
        write_score(&path, valid_score());
        let player = FakePlayer::new();
        let (events, sender) = FakeEvents::new();
        let shutdown = ManualShutdown::default();
        let ui = WatchUi::new();
        let counters = Arc::clone(&ui.0);
        let reporter = OrderingReporter {
            events: Arc::clone(&counters),
            errors: Mutex::new(Vec::new()),
        };
        let options = options(20);

        std::thread::scope(|scope| {
            let handle = scope.spawn(|| {
                run_with_progress(
                    &path,
                    &player,
                    &events,
                    &shutdown,
                    &reporter,
                    &ui,
                    &options,
                )
            });
            trigger_change(&sender, &player);
            wait_until(|| counters.playbacks.load(Ordering::SeqCst) == 1);

            sender
                .send(WatchMessage::Error("transient watch glitch".to_string()))
                .unwrap();
            wait_until(|| reporter.errors.lock().unwrap().len() == 1);
            assert_eq!(counters.suspends.load(Ordering::SeqCst), 1);

            player.last_session().lock().unwrap().error = Some("device unplugged".to_string());
            wait_until(|| reporter.errors.lock().unwrap().len() == 2);

            shutdown.trigger();
            assert!(handle.join().unwrap().is_ok());
        });

        let log = counters.events.lock().unwrap().clone();
        let clear_pos = log.iter().position(|&e| e == "bar_clear").unwrap();
        let last_report_pos = log.iter().rposition(|&e| e == "report").unwrap();
        assert!(
            clear_pos < last_report_pos,
            "expected bar_clear before playback error report: {log:?}"
        );
    }
}
