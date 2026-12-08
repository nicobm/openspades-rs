//! Port of `Sources/Core/Debug.h` and `Sources/Core/Debug.cpp`.
//!
//! The original keeps a thread-local backtrace of marked functions, formats
//! `SPLog` lines with a timestamp and a `[file:line]` prefix, and mirrors the
//! log to stdout, `SystemMessages.log` and an internal bounded console buffer.
//!
//! The line format is kept verbatim:
//!
//! ```text
//! YYYY/MM/DD HH:MM:SS [file.cpp:line] message\r\n
//! ```
//!
//! The C++ code calls `localtime`; this port derives UTC from `SystemTime` so
//! it stays dependency free. `format_log_line` accepts explicit components,
//! which is what the tests and deterministic callers use.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::fs;
use crate::stream::Stream;
use crate::strings::escape_control_characters;

/// Maximum number of lines kept for the internal console.
const CONSOLE_LOG_CAPACITY: usize = 1000;

// ---------------------------------------------------------------------------
// Reflection/backtrace (`Sources/Core/Debug.h`)
// ---------------------------------------------------------------------------

/// Port of `spades::reflection::Function`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Function {
    name: &'static str,
    file: &'static str,
    line: i32,
}

impl Function {
    pub const fn new(name: &'static str, file: &'static str, line: i32) -> Self {
        Self { name, file, line }
    }

    pub const fn name(&self) -> &'static str {
        self.name
    }

    pub const fn file_name(&self) -> &'static str {
        self.file
    }

    pub const fn line_number(&self) -> i32 {
        self.line
    }
}

/// Port of `spades::reflection::BacktraceEntry`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BacktraceEntry {
    function: Function,
}

impl BacktraceEntry {
    pub const fn new(function: Function) -> Self {
        Self { function }
    }

    pub const fn function(&self) -> Function {
        self.function
    }
}

/// Port of `BacktraceRecord` (`std::vector<BacktraceEntry>`).
pub type BacktraceRecord = Vec<BacktraceEntry>;

thread_local! {
    static BACKTRACE: RefCell<BacktraceRecord> = const { RefCell::new(Vec::new()) };
}

static BACKTRACE_STARTED: AtomicBool = AtomicBool::new(false);

/// Port of `spades::reflection::Backtrace`.
///
/// The actual stack lives in a thread-local, as in the original TLS build.
/// `Backtrace` itself is a zero-sized handle used to reach that stack.
#[derive(Debug, Clone, Copy, Default)]
pub struct Backtrace;

impl Backtrace {
    /// Port of `GetGlobalBacktrace`. Returns `None` until `start_backtrace`.
    pub fn get_global_backtrace() -> Option<Backtrace> {
        if BACKTRACE_STARTED.load(Ordering::Acquire) {
            Some(Backtrace)
        } else {
            None
        }
    }

    /// Port of `ThreadExiting`: the thread-local stack is dropped by Rust.
    pub fn thread_exiting() {}

    /// Port of `StartBacktrace`.
    pub fn start_backtrace() {
        BACKTRACE_STARTED.store(true, Ordering::Release);
    }

    /// Port of `Push`.
    pub fn push(entry: BacktraceEntry) {
        BACKTRACE.with(|bt| bt.borrow_mut().push(entry));
    }

    /// Port of `Pop`.
    pub fn pop() {
        BACKTRACE.with(|bt| {
            let mut entries = bt.borrow_mut();
            // `SPAssert(entries.size() > 0)` in the original.
            debug_assert!(!entries.is_empty(), "backtrace underflow");
            entries.pop();
        });
    }

    /// Port of `GetAllEntries`.
    pub fn get_all_entries() -> BacktraceRecord {
        BACKTRACE.with(|bt| bt.borrow().clone())
    }

    /// Port of `GetRecord`.
    pub fn get_record() -> BacktraceRecord {
        Self::get_all_entries()
    }

    /// Port of `ToString`.
    pub fn to_string() -> String {
        backtrace_record_to_string(&Self::get_all_entries())
    }
}

/// Port of `BacktraceRecordToString`.
pub fn backtrace_record_to_string(entries: &[BacktraceEntry]) -> String {
    if entries.is_empty() {
        return "(none)".to_owned();
    }

    let mut message = String::new();
    for entry in entries.iter().rev() {
        let function = entry.function();
        let file = function.file_name();
        let file = match file.rsplit_once('/') {
            Some((_, base)) => base,
            None => file,
        };
        message.push_str(&format!(
            "{} at {}:{}\n",
            function.name(),
            file,
            function.line_number()
        ));
    }
    message
}

/// Port of `BacktraceEntryAdder`. Pops the entry when dropped.
#[derive(Debug)]
pub struct BacktraceEntryAdder {
    pushed: bool,
}

impl BacktraceEntryAdder {
    pub fn new(entry: BacktraceEntry) -> Self {
        let pushed = Backtrace::get_global_backtrace().is_some();
        if pushed {
            Backtrace::push(entry);
        }
        Self { pushed }
    }
}

impl Drop for BacktraceEntryAdder {
    fn drop(&mut self) {
        if self.pushed {
            Backtrace::pop();
        }
    }
}

/// Port of `StartBacktrace`, provided as a free function for callers that do
/// not want to mention the `Backtrace` handle.
pub fn start_backtrace() {
    Backtrace::start_backtrace();
}

// ---------------------------------------------------------------------------
// Log levels
// ---------------------------------------------------------------------------

/// Log severity used by [`log_message_with_level`].
///
/// The original `SPLog` macro has no severity; this port adds one for filtering
/// without changing the line format. `Info` is the default minimum level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub enum LogLevel {
    Trace = 0,
    Debug = 1,
    Info = 2,
    Warning = 3,
    Error = 4,
    None = 5,
}

impl LogLevel {
    /// Parses a level name. Case-insensitive; accepts the common aliases.
    pub fn from_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "trace" | "verbose" => Some(Self::Trace),
            "debug" => Some(Self::Debug),
            "info" | "information" => Some(Self::Info),
            "warn" | "warning" => Some(Self::Warning),
            "error" | "err" | "fatal" => Some(Self::Error),
            "none" | "off" | "quiet" => Some(Self::None),
            _ => None,
        }
    }

    /// Canonical name.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Trace => "trace",
            Self::Debug => "debug",
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Error => "error",
            Self::None => "none",
        }
    }

    /// Upper-case prefix suitable for a log line, e.g. `WARNING`.
    pub const fn prefix(self) -> &'static str {
        match self {
            Self::Trace => "TRACE",
            Self::Debug => "DEBUG",
            Self::Info => "INFO",
            Self::Warning => "WARNING",
            Self::Error => "ERROR",
            Self::None => "NONE",
        }
    }
}

fn level_from_u8(value: u8) -> LogLevel {
    match value {
        0 => LogLevel::Trace,
        1 => LogLevel::Debug,
        2 => LogLevel::Info,
        3 => LogLevel::Warning,
        4 => LogLevel::Error,
        _ => LogLevel::None,
    }
}

static MIN_LOG_LEVEL: AtomicU8 = AtomicU8::new(LogLevel::Info as u8);

/// Sets the minimum level emitted by [`log_message_with_level`].
pub fn set_min_log_level(level: LogLevel) {
    MIN_LOG_LEVEL.store(level as u8, Ordering::Release);
}

/// Returns the current minimum level.
pub fn min_log_level() -> LogLevel {
    level_from_u8(MIN_LOG_LEVEL.load(Ordering::Acquire))
}

// ---------------------------------------------------------------------------
// Timestamps and line formatting
// ---------------------------------------------------------------------------

/// Broken-down UTC timestamp used by [`format_log_line`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LogTimestamp {
    pub year: i64,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

impl LogTimestamp {
    pub const fn new(year: i64, month: u32, day: u32, hour: u32, minute: u32, second: u32) -> Self {
        Self {
            year,
            month,
            day,
            hour,
            minute,
            second,
        }
    }

    /// Converts seconds since the Unix epoch to UTC calendar fields.
    pub fn from_unix_seconds(seconds: i64) -> Self {
        let days = seconds.div_euclid(86_400);
        let time_of_day = seconds.rem_euclid(86_400);
        let (year, month, day) = civil_from_days(days);
        Self {
            year,
            month,
            day,
            hour: (time_of_day / 3_600) as u32,
            minute: ((time_of_day % 3_600) / 60) as u32,
            second: (time_of_day % 60) as u32,
        }
    }

    /// Current UTC time.
    pub fn now() -> Self {
        let seconds = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        Self::from_unix_seconds(seconds)
    }
}

/// Howard Hinnant's `civil_from_days` algorithm.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097; // [0, 146096]
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let mut year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let day = doy - (153 * mp + 2) / 5 + 1; // [1, 31]
    let month = if mp < 10 { mp + 3 } else { mp - 9 }; // [1, 12]
    if month <= 2 {
        year += 1;
    }
    (year, month as u32, day as u32)
}

/// Returns the file name component used in log prefixes.
///
/// The original only looks for `/`, even on Windows; that quirk is kept.
pub fn log_file_name(file: &str) -> &str {
    match file.rsplit_once('/') {
        Some((_, base)) => base,
        None => file,
    }
}

/// Port of the `snprintf` in `LogMessage`, without the trailing call to
/// `EscapeControlCharacters` (the caller applies that to the whole line).
pub fn format_log_line(timestamp: LogTimestamp, file: &str, line: u32, message: &str) -> String {
    format!(
        "{:04}/{:02}/{:02} {:02}:{:02}:{:02} [{}:{}] {}\r\n",
        timestamp.year,
        timestamp.month,
        timestamp.day,
        timestamp.hour,
        timestamp.minute,
        timestamp.second,
        log_file_name(file),
        line,
        message
    )
}

// ---------------------------------------------------------------------------
// `SPLog` / `LogMessage`
// ---------------------------------------------------------------------------

#[derive(Default)]
struct LoggerState {
    attempted_to_initialize: bool,
    stream: Option<Box<dyn Stream>>,
    accumulated: String,
    lines: VecDeque<String>,
    overflow: usize,
}

fn logger() -> &'static Mutex<LoggerState> {
    static LOGGER: OnceLock<Mutex<LoggerState>> = OnceLock::new();
    LOGGER.get_or_init(|| Mutex::new(LoggerState::default()))
}

/// Port of `StartLog`.
pub fn start_log() {
    let mut state = logger().lock().unwrap();
    state.attempted_to_initialize = true;

    let accumulated = std::mem::take(&mut state.accumulated);
    match fs::open_for_writing("SystemMessages.log") {
        Ok(mut stream) => {
            let _ = stream.write(accumulated.as_bytes());
            let _ = stream.flush();
            state.stream = Some(stream);
        }
        Err(_) => {
            // The original would throw here. Logging is best-effort in this
            // port, so keep the lines buffered for the internal console and
            // continue without a file.
            state.accumulated = accumulated;
            state.stream = None;
        }
    }
}

/// Port of `GetBufferedLogLines`. The callback receives one line at a time,
/// including a synthetic line when the bounded buffer overflowed.
pub fn get_buffered_log_lines(mut callback: impl FnMut(String)) {
    let (lines, overflow) = {
        let mut state = logger().lock().unwrap();
        (
            std::mem::take(&mut state.lines),
            std::mem::replace(&mut state.overflow, 0),
        )
    };

    if overflow > 0 {
        callback(format!("[{overflow} log lines were lost]"));
    }
    for line in lines {
        callback(line);
    }
}

fn push_console_line(state: &mut LoggerState, line: String) {
    state.lines.push_back(line);
    if state.lines.len() > CONSOLE_LOG_CAPACITY {
        state.overflow += 1;
        state.lines.pop_front();
    }
}

/// Port of `LogMessage` with an explicit level.
///
/// The emitted line is byte-for-byte the original format (including `\r\n`);
/// the level only controls filtering.
pub fn log_message_with_level(level: LogLevel, file: &str, line: u32, message: impl Into<String>) {
    if level < min_log_level() || level == LogLevel::None {
        return;
    }

    let timestamp = LogTimestamp::now();
    let text = message.into();
    let formatted = format_log_line(timestamp, file, line, &text);
    let escaped = escape_control_characters(&formatted);

    // (1) stdout.
    let mut stdout = std::io::stdout();
    let _ = stdout.write_all(escaped.as_bytes());
    let _ = stdout.flush();

    // (2) `SystemMessages.log`, or the pre-start buffer.
    let mut state = logger().lock().unwrap();
    if state.attempted_to_initialize {
        if let Some(stream) = state.stream.as_mut() {
            let _ = stream.write(escaped.as_bytes());
            let _ = stream.flush();
        }
    } else {
        state.accumulated.push_str(&formatted);
    }

    // (3) The internal console buffer. `\r\n` is removed from the line.
    let console_line = formatted
        .strip_suffix("\r\n")
        .unwrap_or(&formatted)
        .to_owned();
    push_console_line(&mut state, console_line);
}

/// Port of `LogMessage` / `SPLog`.
pub fn log_message(file: &str, line: u32, message: impl Into<String>) {
    log_message_with_level(LogLevel::Info, file, line, message);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_levels_parse() {
        assert_eq!(LogLevel::from_name("INFO"), Some(LogLevel::Info));
        assert_eq!(LogLevel::from_name(" warn "), Some(LogLevel::Warning));
        assert_eq!(LogLevel::from_name("verbose"), Some(LogLevel::Trace));
        assert_eq!(LogLevel::from_name("fatal"), Some(LogLevel::Error));
        assert_eq!(LogLevel::from_name("off"), Some(LogLevel::None));
        assert_eq!(LogLevel::from_name("nonsense"), None);

        assert_eq!(LogLevel::Warning.as_str(), "warning");
        assert_eq!(LogLevel::Warning.prefix(), "WARNING");
        assert!(LogLevel::Info < LogLevel::Warning);
    }

    #[test]
    fn log_line_matches_cpp_format() {
        let ts = LogTimestamp::new(2026, 12, 8, 5, 6, 7);
        assert_eq!(
            format_log_line(ts, "Sources/Core/Debug.cpp", 42, "hello"),
            "2026/12/08 05:06:07 [Debug.cpp:42] hello\r\n"
        );
        // Only '/' is treated as a path separator, as in the original.
        assert_eq!(
            format_log_line(ts, r"C:\Sources\Debug.cpp", 1, ""),
            "2026/12/08 05:06:07 [C:\\Sources\\Debug.cpp:1] \r\n"
        );
    }

    #[test]
    fn unix_epoch_converts_to_utc() {
        let ts = LogTimestamp::from_unix_seconds(0);
        assert_eq!(ts, LogTimestamp::new(1970, 1, 1, 0, 0, 0));
        let ts = LogTimestamp::from_unix_seconds(1_700_000_000);
        assert_eq!(ts, LogTimestamp::new(2023, 11, 14, 22, 13, 20));
    }

    #[test]
    fn backtrace_format_and_adder() {
        assert_eq!(backtrace_record_to_string(&[]), "(none)");

        start_backtrace();
        let entry = BacktraceEntry::new(Function::new("DoThing", "dir/File.cpp", 12));
        let adder = BacktraceEntryAdder::new(entry);
        assert_eq!(
            backtrace_record_to_string(&Backtrace::get_all_entries()),
            "DoThing at File.cpp:12\n"
        );
        drop(adder);
        assert!(Backtrace::get_all_entries().is_empty());
    }
}
