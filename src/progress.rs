//! Console progress bars and cooperative cancellation.
//!
//! `indicatif` and terminal detection are isolated behind the [`RenderProgress`],
//! [`ProgressUi`], and [`PlaybackBar`] traits so rendering and playback can be
//! instrumented without emitting anything on non-TTY `stderr` and without
//! making the existing library entry points observable in tests.

use std::io::IsTerminal;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use indicatif::{ProgressBar, ProgressDrawTarget, ProgressStyle};

use crate::playback::PlaybackProgress;

/// Work units reported every `PROGRESS_CHUNK` samples.
pub(crate) const PROGRESS_CHUNK: usize = 4096;

/// An injectable shutdown boundary (Ctrl-C in production).
pub trait Shutdown: Send + Sync {
    /// Whether termination has been requested.
    fn is_shutdown(&self) -> bool;
}

/// A [`Shutdown`] that never fires, used by one-shot library entry points.
pub struct NeverShutdown;

impl Shutdown for NeverShutdown {
    fn is_shutdown(&self) -> bool {
        false
    }
}

/// Receives rendering progress from synthesis workers.
pub trait RenderProgress: Send + Sync {
    /// Set the total work units for rendering (called once synthesis starts).
    fn set_total(&self, total: u64);
    /// Advance completed work units by `delta`.
    fn inc(&self, delta: u64);
    /// Mark rendering complete (reaches 100% and clears if interactive).
    fn finish(&self);
}

/// A zero-cost [`RenderProgress`] used by non-TTY and test paths.
pub struct NoopRenderProgress;

impl RenderProgress for NoopRenderProgress {
    fn set_total(&self, _total: u64) {}
    fn inc(&self, _delta: u64) {}
    fn finish(&self) {}
}

/// An `indicatif`-backed rendering bar that stays hidden until `set_total`.
pub struct BarRenderProgress {
    pb: ProgressBar,
    total: AtomicU64,
    done: AtomicU64,
    finished: AtomicBool,
    interactive: bool,
}

impl BarRenderProgress {
    fn new(interactive: bool) -> Self {
        Self {
            pb: ProgressBar::hidden(),
            total: AtomicU64::new(0),
            done: AtomicU64::new(0),
            finished: AtomicBool::new(false),
            interactive,
        }
    }

    fn rendering_style() -> ProgressStyle {
        ProgressStyle::with_template("Rendering [{bar:24}] {percent:>3}%")
            .expect("valid rendering template")
            .progress_chars("██░")
    }
}

impl RenderProgress for BarRenderProgress {
    fn set_total(&self, total: u64) {
        self.total.store(total, Ordering::Release);
        if self.interactive {
            self.pb.set_draw_target(ProgressDrawTarget::stderr_with_hz(20));
            self.pb.set_style(Self::rendering_style());
            self.pb.set_length(total.max(1));
            self.pb.set_position(0);
        }
    }

    fn inc(&self, delta: u64) {
        if delta == 0 {
            return;
        }
        let total = self.total.load(Ordering::Acquire);
        let prev = self.done.fetch_add(delta, Ordering::Relaxed);
        let added = prev
            .saturating_add(delta)
            .min(total)
            .saturating_sub(prev.min(total));
        if added > 0 {
            self.pb.inc(added);
        }
    }

    fn finish(&self) {
        if self.finished.swap(true, Ordering::AcqRel) {
            return;
        }
        if self.interactive {
            self.pb.set_position(self.total.load(Ordering::Acquire));
        }
        self.pb.finish_and_clear();
    }
}

impl Drop for BarRenderProgress {
    fn drop(&mut self) {
        if !self.finished.swap(true, Ordering::AcqRel) {
            self.pb.finish_and_clear();
        }
    }
}

/// A playback progress bar, updated from the watch/playback poll loop.
pub trait PlaybackBar {
    /// Update the bar with the latest playback position.
    fn update(&mut self, progress: PlaybackProgress);
    /// Temporarily clear the bar, run `f`, and redraw the bar.
    fn suspend(&mut self, f: &mut dyn FnMut()) {
        f();
    }
    /// Clear the bar from the terminal line (idempotent).
    fn clear(&mut self);
}

/// A zero-cost [`PlaybackBar`].
pub struct NoopPlaybackBar;

impl PlaybackBar for NoopPlaybackBar {
    fn update(&mut self, _progress: PlaybackProgress) {}
    fn clear(&mut self) {}
}

/// Creates rendering and playback bars for a run.
pub trait ProgressUi {
    /// Start a rendering progress bar; dropping or finishing clears it.
    fn start_render(&self) -> Box<dyn RenderProgress>;
    /// Start a playback progress bar for `total_frames` at `sample_rate`.
    fn start_playback(&self, total_frames: usize, sample_rate: u32) -> Box<dyn PlaybackBar>;
}

/// A [`ProgressUi`] that emits nothing, used by non-TTY runs and tests.
pub struct NoopProgressUi;

impl ProgressUi for NoopProgressUi {
    fn start_render(&self) -> Box<dyn RenderProgress> {
        Box::new(NoopRenderProgress)
    }

    fn start_playback(&self, _total_frames: usize, _sample_rate: u32) -> Box<dyn PlaybackBar> {
        Box::new(NoopPlaybackBar)
    }
}

/// A [`ProgressUi`] that draws to `stderr` only when it is a terminal.
pub struct TerminalProgressUi {
    interactive: bool,
}

impl TerminalProgressUi {
    /// Detect whether `stderr` is a terminal once at startup.
    pub fn stderr() -> Self {
        Self {
            interactive: std::io::stderr().is_terminal(),
        }
    }
}

impl ProgressUi for TerminalProgressUi {
    fn start_render(&self) -> Box<dyn RenderProgress> {
        Box::new(BarRenderProgress::new(self.interactive))
    }

    fn start_playback(&self, total_frames: usize, sample_rate: u32) -> Box<dyn PlaybackBar> {
        if !self.interactive {
            return Box::new(NoopPlaybackBar);
        }
        let pb = ProgressBar::new(total_frames.max(1) as u64);
        pb.set_draw_target(ProgressDrawTarget::stderr_with_hz(20));
        pb.set_style(
            ProgressStyle::with_template("Playing   [{bar:24}] {msg}")
                .expect("valid playback template")
                .progress_chars("██░"),
        );
        pb.set_message(format_playback_time(0, total_frames, sample_rate));
        Box::new(BarPlaybackBar { pb })
    }
}

struct BarPlaybackBar {
    pb: ProgressBar,
}

impl PlaybackBar for BarPlaybackBar {
    fn update(&mut self, progress: PlaybackProgress) {
        self.pb
            .set_position(progress.played_frames.min(progress.total_frames) as u64);
        self.pb.set_message(format_playback_time(
            progress.played_frames,
            progress.total_frames,
            progress.sample_rate,
        ));
    }

    fn suspend(&mut self, f: &mut dyn FnMut()) {
        self.pb.suspend(f);
    }

    fn clear(&mut self) {
        self.pb.finish_and_clear();
    }
}

impl Drop for BarPlaybackBar {
    fn drop(&mut self) {
        self.pb.finish_and_clear();
    }
}

/// Format an elapsed/total time pair such as `0:03 (0:14)` or, past an hour,
/// `0:03:12 (1:05:00)`.
pub fn format_playback_time(played_frames: usize, total_frames: usize, sample_rate: u32) -> String {
    if sample_rate == 0 {
        return "0:00 (0:00)".to_string();
    }
    let total_secs = (total_frames as f64 / sample_rate as f64).round() as u64;
    let elapsed_secs = ((played_frames / sample_rate as usize) as u64).min(total_secs);
    if total_secs < 3600 {
        format!(
            "{}:{:02} ({}:{:02})",
            elapsed_secs / 60,
            elapsed_secs % 60,
            total_secs / 60,
            total_secs % 60
        )
    } else {
        format!(
            "{}:{:02}:{:02} ({}:{:02}:{:02})",
            elapsed_secs / 3600,
            (elapsed_secs % 3600) / 60,
            elapsed_secs % 60,
            total_secs / 3600,
            (total_secs % 3600) / 60,
            total_secs % 60
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use std::sync::Arc;

    #[test]
    fn playback_time_formats_within_an_hour() {
        assert_eq!(format_playback_time(3 * 100, 14 * 100, 100), "0:03 (0:14)");
        // 12:05 of 15:30 at 44 Hz.
        assert_eq!(
            format_playback_time(725 * 44, 930 * 44, 44),
            "12:05 (15:30)"
        );
    }

    #[test]
    fn playback_time_formats_past_an_hour() {
        assert_eq!(
            format_playback_time(192 * 100, 65 * 60 * 100, 100),
            "0:03:12 (1:05:00)"
        );
    }

    #[test]
    fn playback_time_clamps_and_handles_zero() {
        assert_eq!(format_playback_time(99, 0, 100), "0:00 (0:00)");
        assert_eq!(format_playback_time(0, 0, 0), "0:00 (0:00)");
        assert_eq!(format_playback_time(9999, 100, 100), "0:01 (0:01)");
    }

    /// A recording spy that counts how often each method is called.
    #[derive(Default)]
    struct SpyProgress {
        total: AtomicUsize,
        increments: AtomicUsize,
        finished: AtomicUsize,
    }

    impl RenderProgress for SpyProgress {
        fn set_total(&self, _total: u64) {
            self.total.fetch_add(1, Ordering::SeqCst);
        }
        fn inc(&self, _delta: u64) {
            self.increments.fetch_add(1, Ordering::SeqCst);
        }
        fn finish(&self) {
            self.finished.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[test]
    fn concurrent_increments_reach_the_total_exactly() {
        let bar = BarRenderProgress::new(false);
        bar.set_total(8_000);
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    for _ in 0..1000 {
                        bar.inc(1);
                    }
                });
            }
        });
        assert_eq!(bar.pb.position(), 8_000);
        assert_eq!(bar.done.load(Ordering::SeqCst), 8000);
        // Over-reporting never exceeds the total.
        bar.inc(50_000);
        assert_eq!(bar.pb.position(), 8_000);
        bar.finish();
    }

    #[test]
    fn bar_progress_inc_is_monotonic_and_bounded() {
        let bar = BarRenderProgress::new(false);
        assert_eq!(bar.pb.position(), 0);
        bar.set_total(100);
        bar.inc(10);
        bar.inc(50);
        bar.inc(100);
        assert_eq!(bar.pb.position(), 100);
        assert_eq!(bar.total.load(Ordering::SeqCst), 100);
        bar.finish();
    }

    #[test]
    fn bar_progress_stays_hidden_until_set_total() {
        let bar = BarRenderProgress::new(false);
        // Without a total, increments are clamped away (the bar stays hidden).
        bar.inc(10);
        assert_eq!(bar.pb.position(), 0);
        bar.set_total(20);
        bar.inc(10);
        assert_eq!(bar.pb.position(), 10);
        bar.finish();
    }

    #[test]
    fn spy_trait_object_is_shareable_across_threads() {
        let spy: Arc<SpyProgress> = Arc::new(SpyProgress::default());
        let progress: Box<dyn RenderProgress> = Box::new(SpinProgress(Arc::clone(&spy)));
        progress.set_total(3);
        progress.inc(2);
        progress.finish();
        assert_eq!(spy.total.load(Ordering::SeqCst), 1);
        assert_eq!(spy.increments.load(Ordering::SeqCst), 1);
        assert_eq!(spy.finished.load(Ordering::SeqCst), 1);
    }

    /// A proxy that forwards to a shared spy, exercising `Sync` suitability.
    struct SpinProgress(Arc<SpyProgress>);

    impl RenderProgress for SpinProgress {
        fn set_total(&self, total: u64) {
            self.0.set_total(total);
        }
        fn inc(&self, delta: u64) {
            self.0.inc(delta);
        }
        fn finish(&self) {
            self.0.finish();
        }
    }
}
