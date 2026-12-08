//! Error type shared by the core crate.
//!
//! The C++ original throws `std::runtime_error`-like exceptions with a
//! formatted message (`SPRaise`). The Rust port returns `Err` everywhere the
//! original throws; the message is kept verbatim so recorded behavior matches.

use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoreError {
    kind: &'static str,
    message: String,
}

impl CoreError {
    pub fn new(kind: &'static str, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }

    pub fn kind(&self) -> &'static str {
        self.kind
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for CoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.kind, self.message)
    }
}

impl std::error::Error for CoreError {}

impl From<std::io::Error> for CoreError {
    fn from(e: std::io::Error) -> Self {
        CoreError::new("IOError", e.to_string())
    }
}

pub type CoreResult<T> = Result<T, CoreError>;
