//! Port of `Sources/Core/Exception.h` and `Sources/Core/Exception.cpp`.
//!
//! The original `Exception` stores two strings: the formatted message and a
//! longer message that appends the source location and the thread's recorded
//! backtrace. This module reproduces the observable `what()` string exactly:
//!
//! ```text
//! <short message>
//! at <file>:<line>
//! <function> at <basename>:<line>
//! ```
//!
//! `SPRaise` sites in the C++ code become `Err(CoreError::new("RuntimeError",
//! ...))` in the port. `Exception` is provided for code paths that want the
//! location/backtrace detail; [`Exception::into_core_error`] converts it to the
//! shared error type without losing the full text.

use std::fmt;

use crate::debug::{backtrace_record_to_string, Backtrace};
use crate::error::CoreError;

/// Port of `spades::Exception`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exception {
    short_message: String,
    message: String,
    file: Option<String>,
    line: Option<i32>,
}

impl Exception {
    /// Port of `Exception(const char *format, ...)` without a source location.
    pub fn new(message: impl Into<String>) -> Self {
        let message = message.into();
        Self {
            short_message: message.clone(),
            message,
            file: None,
            line: None,
        }
    }

    /// Port of `Exception(const char *file, int line, const char *format, ...)`.
    ///
    /// The full message is built as
    /// `Format("{0}\nat {1}:{2}\n{3}", message, file, line, trace.ToString())`.
    pub fn with_location(file: impl Into<String>, line: i32, message: impl Into<String>) -> Self {
        let short_message = message.into();
        let file = file.into();
        let trace = match Backtrace::get_global_backtrace() {
            Some(_) => backtrace_record_to_string(&Backtrace::get_all_entries()),
            None => "(none)".to_owned(),
        };
        let message = format!("{}\nat {}:{}\n{}", short_message, file, line, trace);
        Self {
            short_message,
            message,
            file: Some(file),
            line: Some(line),
        }
    }

    /// Port of `GetShortMessage`.
    pub fn short_message(&self) -> &str {
        &self.short_message
    }

    /// The full message returned by `what()`.
    pub fn message(&self) -> &str {
        &self.message
    }

    /// Source file, when the exception was created with a location.
    pub fn file(&self) -> Option<&str> {
        self.file.as_deref()
    }

    /// Source line, when the exception was created with a location.
    pub fn line(&self) -> Option<i32> {
        self.line
    }

    /// Converts this exception to the shared [`CoreError`], preserving the
    /// full `what()` text.
    pub fn into_core_error(self) -> CoreError {
        CoreError::new("RuntimeError", self.message)
    }

    /// Borrowing variant of [`Self::into_core_error`].
    pub fn to_core_error(&self) -> CoreError {
        CoreError::new("RuntimeError", self.message.clone())
    }
}

impl fmt::Display for Exception {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Exception {}

impl From<Exception> for CoreError {
    fn from(exception: Exception) -> Self {
        exception.into_core_error()
    }
}

/// Convenience used by former `SPRaise` call sites.
pub fn raise(message: impl Into<String>) -> CoreError {
    CoreError::new("RuntimeError", message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::debug::{start_backtrace, Backtrace, BacktraceEntry, BacktraceEntryAdder, Function};

    #[test]
    fn exception_without_location() {
        let exception = Exception::new("Not implemented");
        assert_eq!(exception.short_message(), "Not implemented");
        assert_eq!(exception.message(), "Not implemented");
        assert_eq!(exception.to_string(), "Not implemented");
        assert_eq!(exception.file(), None);
        assert_eq!(exception.line(), None);
    }

    #[test]
    fn exception_what_includes_file_line_and_none() {
        start_backtrace();
        // This test thread's stack must be empty before building the
        // exception.
        assert!(Backtrace::get_all_entries().is_empty());

        let exception = Exception::with_location("Sources/Core/Test.cpp", 42, "Something failed");
        assert_eq!(exception.short_message(), "Something failed");
        assert_eq!(
            exception.message(),
            "Something failed\nat Sources/Core/Test.cpp:42\n(none)"
        );
        assert_eq!(exception.to_string(), exception.message());
    }

    #[test]
    fn exception_what_includes_backtrace_entries() {
        start_backtrace();
        let entry = BacktraceEntry::new(Function::new("DoThing", "Sources/Core/Test.cpp", 7));
        let adder = BacktraceEntryAdder::new(entry);

        let exception = Exception::with_location("Sources/Core/Test.cpp", 42, "Boom");
        assert_eq!(
            exception.message(),
            "Boom\nat Sources/Core/Test.cpp:42\nDoThing at Test.cpp:7\n"
        );

        drop(adder);
    }

    #[test]
    fn exception_maps_to_core_error() {
        let exception = Exception::with_location("file.cpp", 3, "Bad");
        let error: CoreError = exception.clone().into();
        assert_eq!(error.kind(), "RuntimeError");
        assert_eq!(error.message(), exception.message());
        assert_eq!(error.message(), "Bad\nat file.cpp:3\n(none)");
    }
}
