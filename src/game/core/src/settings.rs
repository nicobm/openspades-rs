//! Port of `Sources/Core/Settings.h` / `Settings.cpp`.
//!
//! The config file is `SPConfig.cfg` in the writable resource directory. The
//! parser (comments, `\xHH` escapes, backslash line continuation) and the
//! writer (78-column wrapping, escaping) are kept equivalent to the original.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, OnceLock};

use crate::fs;
use crate::strings::{get_code_point_from_utf8_string, split_into_lines};

pub const CONFIG_FILE: &str = "SPConfig.cfg";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingItemFlags {
    #[default]
    None,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SettingItemDescriptor {
    pub default_value: String,
    pub flags: SettingItemFlags,
}

impl SettingItemDescriptor {
    pub fn new(default_value: impl Into<String>) -> Self {
        Self {
            default_value: default_value.into(),
            flags: SettingItemFlags::None,
        }
    }
}

type Listener = Arc<dyn Fn(&str) + Send + Sync>;

#[derive(Clone)]
struct Item {
    name: String,
    string: String,
    value: f32,
    int_value: i32,
    descriptor: Option<SettingItemDescriptor>,
    defaults: bool,
    listeners: Vec<(u64, Listener)>,
}

impl Item {
    fn new(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            string: String::new(),
            value: 0.0,
            int_value: 0,
            descriptor: None,
            defaults: true,
            listeners: Vec::new(),
        }
    }

    fn set_string(&mut self, value: &str) {
        self.string = value.to_owned();
        self.value = c_atof(value);
        self.int_value = c_atoi(value);
        self.defaults = false;
        self.notify();
    }

    fn set_int(&mut self, value: i32) {
        self.string = value.to_string();
        self.int_value = value;
        self.value = value as f32;
        self.defaults = false;
        self.notify();
    }

    fn set_float(&mut self, value: f32) {
        // `sprintf("%f")` prints six digits after the decimal point.
        self.string = format!("{value:.6}");
        self.int_value = value as i32;
        self.value = value;
        self.defaults = false;
        self.notify();
    }

    fn notify(&self) {
        for (_, listener) in &self.listeners {
            listener(&self.name);
        }
    }
}

#[derive(Default)]
struct SettingsInner {
    items: BTreeMap<String, Item>,
    loaded: bool,
    next_listener_id: u64,
}

impl SettingsInner {
    fn get_item(&mut self, name: &str, descriptor: Option<&SettingItemDescriptor>) -> &mut Item {
        let item = self
            .items
            .entry(name.to_owned())
            .or_insert_with(|| Item::new(name));

        if let Some(descriptor) = descriptor {
            match &item.descriptor {
                Some(existing) => {
                    if existing != descriptor {
                        // The original logs a warning here. Keep going: the
                        // first descriptor wins, as in the C++ code.
                    }
                }
                None => {
                    item.descriptor = Some(descriptor.clone());
                    if item.defaults {
                        item.value = c_atof(&descriptor.default_value);
                        item.int_value = c_atoi(&descriptor.default_value);
                        item.string = descriptor.default_value.clone();
                    }
                }
            }
        }

        item
    }
}

static SETTINGS: OnceLock<Mutex<SettingsInner>> = OnceLock::new();

fn settings() -> &'static Mutex<SettingsInner> {
    SETTINGS.get_or_init(|| Mutex::new(SettingsInner::default()))
}

/// Port of `Settings::ItemHandle`.
///
/// The handle stores the name and descriptor and looks the item up on each
/// access, which replaces the original's raw item pointer with the same
/// observable behavior and no lifetime hazards.
#[derive(Debug, Clone)]
pub struct SettingHandle {
    name: String,
    descriptor: Option<SettingItemDescriptor>,
}

impl SettingHandle {
    pub fn new(name: impl Into<String>, descriptor: Option<SettingItemDescriptor>) -> Self {
        let name = name.into();
        {
            let mut inner = settings().lock().unwrap();
            inner.get_item(&name, descriptor.as_ref());
        }
        Self { name, descriptor }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn descriptor(&self) -> Option<&SettingItemDescriptor> {
        self.descriptor.as_ref()
    }

    pub fn is_unknown(&self) -> bool {
        let mut inner = settings().lock().unwrap();
        inner.get_item(&self.name, None).descriptor.is_none()
    }

    fn with_item<R>(&self, f: impl FnOnce(&mut Item) -> R) -> R {
        let mut inner = settings().lock().unwrap();
        let item = inner.get_item(&self.name, self.descriptor.as_ref());
        f(item)
    }

    fn with_item_ref<R>(&self, f: impl FnOnce(&Item) -> R) -> R {
        let mut inner = settings().lock().unwrap();
        let item = inner.get_item(&self.name, self.descriptor.as_ref());
        f(item)
    }

    pub fn get_string(&self) -> String {
        self.with_item_ref(|i| i.string.clone())
    }

    pub fn get_int(&self) -> i32 {
        self.with_item_ref(|i| i.int_value)
    }

    pub fn get_float(&self) -> f32 {
        self.with_item_ref(|i| i.value)
    }

    pub fn get_bool(&self) -> bool {
        self.with_item_ref(|i| i.int_value != 0)
    }

    pub fn set_string(&self, value: impl Into<String>) {
        let value = value.into();
        self.with_item(|i| i.set_string(&value));
    }

    pub fn set_int(&self, value: i32) {
        self.with_item(|i| i.set_int(value));
    }

    pub fn set_float(&self, value: f32) {
        self.with_item(|i| i.set_float(value));
    }

    pub fn add_listener(&self, listener: Listener) -> u64 {
        let mut inner = settings().lock().unwrap();
        let id = inner.next_listener_id;
        inner.next_listener_id += 1;
        let item = inner.get_item(&self.name, self.descriptor.as_ref());
        item.listeners.push((id, listener));
        id
    }

    pub fn remove_listener(&self, id: u64) {
        let mut inner = settings().lock().unwrap();
        let item = inner.get_item(&self.name, self.descriptor.as_ref());
        item.listeners.retain(|(listener_id, _)| *listener_id != id);
    }
}

/// Registers a setting and returns its handle (the `SPADES_SETTING` macro).
pub fn define_setting(name: &str, default_value: &str) -> SettingHandle {
    SettingHandle::new(name, Some(SettingItemDescriptor::new(default_value)))
}

/// Registers a setting without a descriptor (the `SPADES_SETTING` macro).
pub fn setting(name: &str) -> SettingHandle {
    SettingHandle::new(name, None)
}

/// Port of `Settings::Load`.
pub fn load() {
    let text = match fs::file_exists(CONFIG_FILE) {
        false => {
            settings().lock().unwrap().loaded = false;
            return;
        }
        true => match fs::read_all_bytes(CONFIG_FILE) {
            Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            Err(_) => {
                settings().lock().unwrap().loaded = false;
                return;
            }
        },
    };

    let lines = split_into_lines(&text);
    let mut line = 0usize;

    while line < lines.len() {
        let mut current = lines[line].clone();
        if let Some(pos) = current.find('#') {
            current.truncate(pos);
        }
        if current.trim_start_matches(' ').is_empty() {
            line += 1;
            continue;
        }

        let mut line_buf = current;
        let mut line_pos = 0usize;

        let key_bytes = read_string(&lines, &mut line, &mut line_buf, &mut line_pos, true);
        if line_pos >= line_buf.len() {
            // "Warning: no value provided" in the original.
        }
        line_pos += 1;
        let val_bytes = read_string(&lines, &mut line, &mut line_buf, &mut line_pos, false);

        let key = String::from_utf8_lossy(&key_bytes).into_owned();
        let val = String::from_utf8_lossy(&val_bytes).into_owned();
        {
            let mut inner = settings().lock().unwrap();
            inner.get_item(&key, None).set_string(&val);
        }
        line += 1;
    }

    settings().lock().unwrap().loaded = true;
}

fn read_string(
    lines: &[String],
    line: &mut usize,
    line_buf: &mut String,
    line_pos: &mut usize,
    stop_at_colon: bool,
) -> Vec<u8> {
    let mut buffer = Vec::new();
    while *line_pos < line_buf.len() && line_buf.as_bytes()[*line_pos] == b' ' {
        *line_pos += 1;
    }
    while *line_pos < line_buf.len() {
        // The buffer can be replaced by a line continuation below, so take a
        // fresh copy at the top of every iteration.
        let bytes = line_buf.as_bytes().to_vec();
        let b = bytes[*line_pos];
        if b == b'\\' && *line_pos + 1 == bytes.len() && *line < lines.len().saturating_sub(1) {
            // Line continuation.
            *line += 1;
            *line_buf = lines[*line].clone();
            *line_pos = 0;
            continue;
        } else if b == b'\\' && *line_pos + 3 < bytes.len() && bytes[*line_pos + 1] == b'x' {
            let d1 = hex_digit(bytes[*line_pos + 2]);
            let d2 = hex_digit(bytes[*line_pos + 3]);
            if let (Some(d1), Some(d2)) = (d1, d2) {
                buffer.push((d1 << 4) | d2);
                *line_pos += 3;
            } else {
                buffer.push(b);
                *line_pos += 1;
            }
        } else if b == b'\\' && *line_pos + 1 < bytes.len() {
            let esc = bytes[*line_pos + 1];
            buffer.push(match esc {
                b'n' => b'\n',
                b'r' => b'\r',
                b't' => b'\t',
                other => other,
            });
            *line_pos += 2;
        } else if b == b':' && stop_at_colon {
            break;
        } else {
            buffer.push(b);
            *line_pos += 1;
        }
    }
    buffer
}

fn hex_digit(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

/// Port of `Settings::Save`.
pub fn save() {
    let inner = settings().lock().unwrap();
    let mut buffer = String::from("# OpenSpades config file\n#\n\n");
    let mut column = 0usize;

    for item in inner.items.values() {
        emit_string(&mut buffer, &mut column, &item.name, true);
        buffer.push_str(": ");
        column += 2;
        emit_string(&mut buffer, &mut column, &item.string, false);
        buffer.push('\n');
        column = 0;
    }
    drop(inner);

    if let Ok(mut stream) = fs::open_for_writing(CONFIG_FILE) {
        let _ = stream.write(buffer.as_bytes());
        let _ = stream.flush();
    }
}

fn emit_string(buffer: &mut String, column: &mut usize, value: &str, escape_colon: bool) {
    let bytes = value.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() && bytes[i] == b' ' {
        if *column > 78 {
            buffer.push_str("\\\n");
            *column = 0;
        }
        buffer.push_str("\\ ");
        *column += 2;
        i += 1;
    }

    while i < bytes.len() {
        if *column > 78 {
            buffer.push_str("\\\n");
            *column = 0;
        }
        let uc = bytes[i];
        match uc {
            b'\n' => {
                buffer.push_str("\\n");
                *column += 2;
                i += 1;
            }
            b'\r' => {
                buffer.push_str("\\r");
                *column += 2;
                i += 1;
            }
            b'\t' => {
                buffer.push_str("\\t");
                *column += 2;
                i += 1;
            }
            _ => {
                let (_, size) = get_code_point_from_utf8_string(bytes, i);
                let size = if uc < 0x80 { 1 } else { size };
                let invalid = uc >= 0x80 && size == 0;
                if uc == b'#' || (escape_colon && uc == b':') || uc < 0x20 || invalid || size >= 5 {
                    const HEX: &[u8; 16] = b"0123456789abcdef";
                    buffer.push_str("\\x");
                    buffer.push(HEX[(uc >> 4) as usize] as char);
                    buffer.push(HEX[(uc & 15) as usize] as char);
                    *column += 3;
                    i += 1;
                } else {
                    let end = (i + size).min(bytes.len());
                    buffer.push_str(&value[i..end]);
                    *column += size;
                    i = end;
                }
            }
        }
    }
}

/// Port of `Settings::Flush`.
pub fn flush() {
    if settings().lock().unwrap().loaded {
        save();
    }
}

/// Port of `Settings::GetAllItemNames` (already sorted by the `BTreeMap`).
pub fn get_all_item_names() -> Vec<String> {
    settings().lock().unwrap().items.keys().cloned().collect()
}

// --- C numeric parsing -----------------------------------------------------

/// `atoi`: optional whitespace, optional sign, then digits until the first
/// non-digit. Returns 0 when no digits are present (like the C function).
fn c_atoi(text: &str) -> i32 {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    let mut sign = 1i64;
    if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
        if bytes[i] == b'-' {
            sign = -1;
        }
        i += 1;
    }
    let mut value = 0i64;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        value = value
            .saturating_mul(10)
            .saturating_add((bytes[i] - b'0') as i64);
        i += 1;
    }
    (value * sign) as i32
}

/// `atof`: optional whitespace, optional sign, digits, fraction and exponent.
/// Returns 0.0 when no number can be parsed.
fn c_atof(text: &str) -> f32 {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    let start = i;
    if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
        i += 1;
    }
    let mut seen_digit = false;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
        seen_digit = true;
    }
    if i < bytes.len() && bytes[i] == b'.' {
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
            seen_digit = true;
        }
    }
    if !seen_digit {
        return 0.0;
    }
    if i < bytes.len() && (bytes[i] == b'e' || bytes[i] == b'E') {
        let mark = i;
        i += 1;
        if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
            i += 1;
        }
        let digits_start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i == digits_start {
            i = mark;
        }
    }
    text[start..i].parse::<f32>().unwrap_or(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atoi_and_atof_match_c() {
        assert_eq!(c_atoi("  -42abc"), -42);
        assert_eq!(c_atoi("+7"), 7);
        assert_eq!(c_atoi("abc"), 0);
        assert_eq!(c_atof("  1.5e2x"), 150.0);
        assert_eq!(c_atof("nope"), 0.0);
        assert_eq!(c_atof("-0.25"), -0.25);
    }

    #[test]
    fn handles_store_values() {
        let h = define_setting("test_setting_a", "12");
        assert_eq!(h.get_int(), 12);
        assert_eq!(h.get_string(), "12");
        h.set_int(42);
        assert_eq!(h.get_int(), 42);
        assert_eq!(h.get_string(), "42");
        h.set_float(1.5);
        assert_eq!(h.get_string(), "1.500000");
        assert_eq!(h.get_float(), 1.5);
        h.set_string("1");
        assert!(h.get_bool());
    }

    #[test]
    fn listeners_fire() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let h = define_setting("test_setting_b", "0");
        let count = Arc::new(AtomicUsize::new(0));
        let c = count.clone();
        let id = h.add_listener(Arc::new(move |_| {
            c.fetch_add(1, Ordering::SeqCst);
        }));
        h.set_int(1);
        h.set_int(2);
        assert_eq!(count.load(Ordering::SeqCst), 2);
        h.remove_listener(id);
        h.set_int(3);
        assert_eq!(count.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn parse_escapes_and_continuation() {
        let lines = split_into_lines("a: x\\x41\\n\\\ncont\nb: 2");
        let mut line = 0usize;
        let mut buf = lines[0].clone();
        let mut pos = 0usize;
        let _ = read_string(&lines, &mut line, &mut buf, &mut pos, true);
        pos += 1;
        let val = read_string(&lines, &mut line, &mut buf, &mut pos, false);
        // Faithful to the original: `linePos += 3` leaves the second hex digit
        // in the input, so `\x41` yields "A1". Kept as-is until a separate,
        // approved fix can change it.
        assert_eq!(val, b"xA1\ncont");
    }

    #[test]
    fn writer_escapes() {
        let mut out = String::new();
        let mut col = 0;
        emit_string(&mut out, &mut col, "a:b#c\td", true);
        assert_eq!(out, "a\\x3ab\\x23c\\td");
    }

    #[test]
    fn save_and_load_roundtrip() {
        let _guard = fs::test_lock();
        fs::close();
        let dir = std::env::temp_dir().join(format!(
            "osp-settings-{}-{}",
            std::process::id(),
            crate::math::sample_random()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        fs::add_file_system(Arc::new(crate::fs::DirectoryFileSystem::new(&dir, true)));

        let h = define_setting("test_roundtrip_key", "old");
        h.set_string("new value");
        save();
        h.set_string("changed");
        load();
        assert_eq!(h.get_string(), "new value");

        fs::close();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn format_helper_used() {
        // `format_text` is part of the same translation unit in the original.
        assert_eq!(crate::strings::format_text("{0}", &["x"]).unwrap(), "x");
    }
}
