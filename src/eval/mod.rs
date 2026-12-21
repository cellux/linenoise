//! Score evaluation: scopes, signals, block compilation, voices, and mixing.
//!
//! A command is prepared into a [`command::CommandRecipe`] and materialized
//! into note events. Each untied, non-rest note creates an independent voice
//! whose oscillator phase starts at zero; tied notes update the active voice's
//! scalar controls without restarting its phase or envelope. Voices may
//! overlap, and a pattern's rendered buffer grows to hold release tails while
//! its logical duration stays based on the sum of onset `step` intervals.

mod command;
mod compile;
mod evaluator;
mod program;
mod render;
mod scope;
mod signal;

#[cfg(test)]
mod tests;

use crate::error::{Error, Result};
use crate::progress::{NeverShutdown, NoopRenderProgress, RenderProgress, Shutdown};
use crate::score;

/// The result of a cancellable render.
#[derive(Debug)]
pub enum RenderOutcome {
    /// Synthesis completed and the render is ready.
    Completed(Render),
    /// Cooperative cancellation was requested mid-render.
    Cancelled,
}

/// Internal variable sentinels bound in a block's base scope so `$pitch` and
/// `$amp` resolve to the command's per-voice pitch and amp tracks.
pub(crate) const SENTINEL_PITCH: &str = "\u{1}p";
pub(crate) const SENTINEL_AMP: &str = "\u{1}a";

/// The result of rendering a score.
#[derive(Debug)]
pub struct Render {
    /// Channel-interleaved float samples in `[-1.0, 1.0]`: `ch=1` is mono,
    /// `ch=2` is `[L0, R0, L1, R1, ...]`. Length is `frame_count * channels`.
    pub samples: Vec<f64>,
    pub sample_rate: u32,
    pub channels: u16,
}

/// Parse and render a complete source file.
pub fn render(source: &str) -> Result<Render> {
    match render_with_progress(source, &NoopRenderProgress, &NeverShutdown)? {
        RenderOutcome::Completed(render) => Ok(render),
        RenderOutcome::Cancelled => Ok(Render {
            samples: Vec::new(),
            sample_rate: 0,
            channels: 0,
        }),
    }
}

/// Parse and render a complete source file with cooperative progress reporting
/// and cancellation.
pub fn render_with_progress(
    source: &str,
    progress: &dyn RenderProgress,
    shutdown: &dyn Shutdown,
) -> Result<RenderOutcome> {
    let items = score::parse(source)?;
    let mut evaluator = evaluator::Evaluator::new();
    for item in &items {
        evaluator.exec_item(item)?;
    }
    evaluator.finish_with_progress(progress, shutdown)
}

/// Reject internal sentinel bytes in a context that requires a scalar value.
pub(crate) fn reject_sentinels(text: &str, line: usize) -> Result<()> {
    if text.contains('\u{1}') {
        return Err(Error::at(
            line,
            "a block signal tap or $pitch/$amp cannot be used where a scalar value is required",
        ));
    }
    Ok(())
}

/// Convert a logical sample position to a `usize` sample index.
pub(crate) fn to_sample_index(value: f64, line: usize) -> Result<usize> {
    if !value.is_finite() || value < 0.0 {
        return Err(Error::at(
            line,
            "command duration is not a finite non-negative time",
        ));
    }
    let rounded = value.round();
    if rounded >= usize::MAX as f64 {
        return Err(Error::at(line, "command duration is too long to render"));
    }
    Ok(rounded as usize)
}
