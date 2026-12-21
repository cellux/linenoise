//! `linenoise`: a small command-line score compiler that renders `.ln` files
//! to 16-bit PCM WAV.

pub mod app;
pub mod builtin;
pub mod chord;
pub mod cli;
pub mod dsp;
pub mod error;
pub mod eval;
pub mod expr;
pub mod params;
pub mod playback;
pub mod progress;
pub mod scale;
pub mod score;
pub mod signal;
pub mod signal_expr;
pub mod util;
pub mod watch;
pub mod wav;

pub use error::{Error, Result};
pub use eval::{render, Render};
