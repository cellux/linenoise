//! Pure, allocation-light DSP algorithms used by stack instrument blocks.
//!
//! These modules deliberately know nothing about the score language: each type
//! is a small state machine whose `process` methods take already-evaluated
//! scalar parameters per sample. The evaluator owns parameter resolution and
//! drives these machines. Stereo frames are `[f64; 2]`; a mono signal is
//! written identically to both channels by its caller.

pub mod cv;
pub mod filter;
pub mod fx;
pub mod osc;

/// One stereo sample frame.
pub type Frame = [f64; 2];

/// Sum two frames.
pub fn frame_add(a: Frame, b: Frame) -> Frame {
    [a[0] + b[0], a[1] + b[1]]
}

/// Scale a frame by a scalar.
pub fn frame_scale(a: Frame, scale: f64) -> Frame {
    [a[0] * scale, a[1] * scale]
}

/// Continuous saturation used by the filter and distortion effects.
///
/// `saturate(x, d)` is the identity at `d = 0` and `tanh(8d·x)/tanh(8d)`
/// otherwise, so it is C^∞ continuous in `d`.
pub fn saturate(x: f64, d: f64) -> f64 {
    let a = 8.0 * d;
    if a < 1e-6 {
        x
    } else {
        (a * x).tanh() / a.tanh()
    }
}

/// Apply [`saturate`] to both channels of a stereo frame, computing `a.tanh()` once.
pub fn saturate_frame(frame: Frame, d: f64) -> Frame {
    let a = 8.0 * d;
    if a < 1e-6 {
        frame
    } else {
        let inv = 1.0 / a.tanh();
        [(a * frame[0]).tanh() * inv, (a * frame[1]).tanh() * inv]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saturate_is_continuous_at_zero() {
        assert!((saturate(0.3, 0.0) - 0.3).abs() < 1e-12);
        // Approaching d = 0 from above converges to the identity.
        assert!((saturate(0.3, 1e-7) - 0.3).abs() < 1e-6);
        // Large drive saturates large inputs toward ±1.
        assert!((saturate(10.0, 1.0) - 1.0).abs() < 1e-6);
        assert!((saturate(-10.0, 1.0) + 1.0).abs() < 1e-6);
    }

    #[test]
    fn frame_helpers() {
        assert_eq!(frame_add([1.0, 2.0], [3.0, 4.0]), [4.0, 6.0]);
        assert_eq!(frame_scale([1.0, -2.0], 0.5), [0.5, -1.0]);
    }
}
