//! Error type shared across the compiler.

use std::fmt;

/// A compilation or rendering error.
///
/// `line` is the 1-based source line the error belongs to, when known.
/// Errors that do not belong to a specific line (for example a mix that
/// exceeds the legal amplitude range, or an I/O failure) leave it unset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub line: Option<usize>,
    pub message: String,
}

impl Error {
    pub fn new(message: impl Into<String>) -> Self {
        Error {
            line: None,
            message: message.into(),
        }
    }

    pub fn at(line: usize, message: impl Into<String>) -> Self {
        Error {
            line: Some(line),
            message: message.into(),
        }
    }

    /// Replace the message while keeping the current line.
    pub fn with_message(self, message: impl Into<String>) -> Self {
        Error {
            line: self.line,
            message: message.into(),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.line {
            Some(line) => write!(f, "line {}: {}", line, self.message),
            None => write!(f, "{}", self.message),
        }
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;
