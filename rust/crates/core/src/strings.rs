//! Port of the utility parts of `Sources/Core/Strings.h` / `Strings.cpp`.
//!
//! The OpenSpades formatter is a small `{index[:format]}` substitution, not
//! Rust's `format!` syntax. `format_text` mirrors it, including the error
//! messages raised for malformed templates. The optional `:format` part is
//! parsed but not applied by the original either.

use crate::error::{CoreError, CoreResult};
use crate::math::{IntVector3, Vector2, Vector3, Vector4};

fn raise(message: String) -> CoreError {
    CoreError::new("RuntimeError", message)
}

/// Converts a value to the string the C++ `ToString` overload would produce.
pub trait ToStringValue {
    fn to_string_value(&self) -> String;
}

impl ToStringValue for str {
    fn to_string_value(&self) -> String {
        self.to_owned()
    }
}
impl ToStringValue for String {
    fn to_string_value(&self) -> String {
        self.clone()
    }
}
impl ToStringValue for &str {
    fn to_string_value(&self) -> String {
        (*self).to_owned()
    }
}
impl ToStringValue for bool {
    fn to_string_value(&self) -> String {
        if *self {
            "1".into()
        } else {
            "0".into()
        }
    }
}
macro_rules! to_string_int {
    ($($t:ty),*) => {$(
        impl ToStringValue for $t {
            fn to_string_value(&self) -> String { self.to_string() }
        }
    )*};
}
to_string_int!(i8, i16, i32, i64, isize, u8, u16, u32, u64, usize);
impl ToStringValue for f32 {
    /// `std::to_string(float)` uses `%f`: six digits after the decimal point.
    fn to_string_value(&self) -> String {
        format!("{:.6}", self)
    }
}
impl ToStringValue for f64 {
    fn to_string_value(&self) -> String {
        format!("{:.6}", self)
    }
}
impl ToStringValue for Vector2 {
    fn to_string_value(&self) -> String {
        format!("[{:.6}, {:.6}]", self.x, self.y)
    }
}
impl ToStringValue for Vector3 {
    fn to_string_value(&self) -> String {
        format!("[{:.6}, {:.6}, {:.6}]", self.x, self.y, self.z)
    }
}
impl ToStringValue for Vector4 {
    fn to_string_value(&self) -> String {
        format!(
            "[{:.6}, {:.6}, {:.6}, {:.6}]",
            self.x, self.y, self.z, self.w
        )
    }
}
impl ToStringValue for IntVector3 {
    fn to_string_value(&self) -> String {
        format!("[{}, {}, {}]", self.x, self.y, self.z)
    }
}

/// Port of `Format(const char *, ...)`.
///
/// `{0}`, `{1}`, ... are replaced by the matching argument. `{0:...}` is
/// accepted and the format specifier is ignored, as in the original.
pub fn format_text<T: ToStringValue>(template: &str, args: &[T]) -> CoreResult<String> {
    if !template.contains('{') {
        return Ok(template.to_owned());
    }
    if args.is_empty() {
        return Err(raise(format!(
            "Malformed format string (using non-existent parameter. no parameter provided): {template}"
        )));
    }

    let bytes = template.as_bytes();
    let mut out = String::with_capacity(template.len() + 16);

    // Text before the first placeholder.
    let first = template.find('{').unwrap();
    out.push_str(&template[..first]);
    let mut index = first;

    while index < bytes.len() {
        // `str[index]` must be '{' here.
        index += 1;
        let rest = &template[index..];
        let end_rel = rest.find([':', '}']).ok_or_else(|| {
            raise(format!(
                "Malformed format string (placeholder is not closed): {template}"
            ))
        })?;
        let end_index = index + end_rel;

        let num_part = &template[index..end_index];
        let param_index: usize = num_part.parse().map_err(|_| {
            raise(format!(
                "Malformed format string (failed to parse parameter index): {template}"
            ))
        })?;
        if param_index >= args.len() {
            return Err(raise(format!(
                "Malformed format string (using non-existent parameter index {param_index}): {template}"
            )));
        }

        if template.as_bytes()[end_index] == b':' {
            // Skip the format specifier up to '}'.
            index = end_index + 1;
            let close_rel = template[index..].find('}').ok_or_else(|| {
                raise(format!(
                    "Malformed format string (placeholder is not closed): {template}"
                ))
            })?;
            index = index + close_rel + 1;
        } else {
            index = end_index + 1;
        }

        out.push_str(&args[param_index].to_string_value());

        // Text until the next placeholder (or the end).
        let next = template[index..].find('{');
        match next {
            Some(rel) => {
                out.push_str(&template[index..index + rel]);
                index += rel;
            }
            None => {
                out.push_str(&template[index..]);
                break;
            }
        }
    }

    Ok(out)
}

/// Convenience: format with no arguments, rejecting templates with `{`.
pub fn format_plain(template: &str) -> CoreResult<String> {
    if template.contains('{') {
        return Err(raise(format!(
            "Malformed format string (using non-existent parameter. no parameter provided): {template}"
        )));
    }
    Ok(template.to_owned())
}

/// Port of `Replace`.
pub fn replace(text: &str, before: &str, after: &str) -> String {
    if before.is_empty() {
        // The C++ implementation would loop forever; callers never pass an
        // empty needle. Returning the input is the only sane behavior.
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut pos = 0usize;
    while pos < text.len() {
        match text[pos..].find(before) {
            Some(rel) => {
                let new_pos = pos + rel;
                out.push_str(&text[pos..new_pos]);
                out.push_str(after);
                pos = new_pos + before.len();
            }
            None => {
                out.push_str(&text[pos..]);
                break;
            }
        }
    }
    out
}

/// Port of `Split` (note: an empty input yields an empty vector, and a
/// trailing separator does not produce a trailing empty element).
pub fn split(text: &str, sep: &str) -> Vec<String> {
    let mut out = Vec::new();
    if text.is_empty() {
        return out;
    }
    if sep.is_empty() {
        return out;
    }
    let mut pos = 0usize;
    while pos < text.len() {
        match text[pos..].find(sep) {
            Some(rel) => {
                let new_pos = pos + rel;
                out.push(text[pos..new_pos].to_owned());
                pos = new_pos + sep.len();
            }
            None => {
                out.push(text[pos..].to_owned());
                break;
            }
        }
    }
    out
}

/// Port of `SplitIntoLines`: the first newline character seen (CR or LF)
/// determines the separator; the other one is ignored.
pub fn split_into_lines(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut new_line_char: Option<u8> = None;
    let mut buf = String::new();
    for &b in text.as_bytes() {
        if b == 13 || b == 10 {
            if new_line_char.is_none() {
                new_line_char = Some(b);
            }
            if Some(b) != new_line_char {
                continue;
            }
            out.push(std::mem::take(&mut buf));
            continue;
        }
        // Rebuild the string byte by byte; callers pass UTF-8.
        buf.push(b as char);
    }
    out.push(buf);
    out
}

/// Port of `EscapeControlCharacters`.
pub fn escape_control_characters(text: &str) -> String {
    const NAMES: [&str; 32] = [
        "NUL", "SOH", "STX", "ETX", "EOT", "ENQ", "ACK", "BEL", "BS", "TAB", "LF", "VT", "FF",
        "CR", "SO", "SI", "DLE", "DC1", "DC2", "DC3", "DC4", "NAK", "SYN", "ETB", "CAN", "EM",
        "SUB", "ESC", "FS", "GS", "RS", "US",
    ];
    let mut out = String::with_capacity(text.len() * 2);
    for &b in text.as_bytes() {
        if b < 0x20 && b != 10 && b != 13 && b != 9 {
            out.push('<');
            out.push_str(NAMES[b as usize]);
            out.push('>');
        } else {
            out.push(b as char);
        }
    }
    out
}

/// Port of `GetCodePointFromUTF8String`. Returns `(codepoint, num_bytes)`.
pub fn get_code_point_from_utf8_string(text: &[u8], start: usize) -> (u32, usize) {
    if start >= text.len() {
        return (0, 0);
    }
    let c0 = text[start];
    if c0 & 0x80 == 0 {
        return (c0 as u32, 1);
    }
    if c0 & 0xe0 == 0xc0 && start + 2 <= text.len() {
        let ret = ((c0 as u32 & 0x1f) << 6) | (text[start + 1] as u32 & 0x3f);
        return (ret, 2);
    }
    if c0 & 0xf0 == 0xe0 && start + 3 <= text.len() {
        let ret = ((c0 as u32 & 0x0f) << 12)
            | ((text[start + 1] as u32 & 0x3f) << 6)
            | (text[start + 2] as u32 & 0x3f);
        return (ret, 3);
    }
    if c0 & 0xf8 == 0xf0 && start + 4 <= text.len() {
        let ret = ((c0 as u32 & 0x07) << 18)
            | ((text[start + 1] as u32 & 0x3f) << 12)
            | ((text[start + 2] as u32 & 0x3f) << 6)
            | (text[start + 3] as u32 & 0x3f);
        return (ret, 4);
    }
    if c0 & 0xfc == 0xf8 && start + 5 <= text.len() {
        let ret = ((c0 as u32 & 0x03) << 24)
            | ((text[start + 1] as u32 & 0x3f) << 18)
            | ((text[start + 2] as u32 & 0x3f) << 12)
            | ((text[start + 3] as u32 & 0x3f) << 6)
            | (text[start + 4] as u32 & 0x3f);
        return (ret, 5);
    }
    if c0 & 0xfe == 0xfc && start + 6 <= text.len() {
        let ret = ((c0 as u32 & 0x01) << 30)
            | ((text[start + 1] as u32 & 0x3f) << 24)
            | ((text[start + 2] as u32 & 0x3f) << 18)
            | ((text[start + 3] as u32 & 0x3f) << 12)
            | ((text[start + 4] as u32 & 0x3f) << 6)
            | (text[start + 5] as u32 & 0x3f);
        return (ret, 6);
    }
    // Invalid UTF-8: the original returns the raw byte.
    (c0 as u32, 1)
}

/// Port of `CodePointToUTF8`.
pub fn code_point_to_utf8(out: &mut Vec<u8>, cp: u32) {
    if cp < 0x80 {
        out.push(cp as u8);
    } else if cp < 0x800 {
        out.push(((cp >> 6) | 0xc0) as u8);
        out.push(((cp & 0x3f) | 0x80) as u8);
    } else if cp < 0x10000 {
        out.push(((cp >> 12) | 0xe0) as u8);
        out.push((((cp >> 6) & 0x3f) | 0x80) as u8);
        out.push(((cp & 0x3f) | 0x80) as u8);
    } else if cp < 0x200000 {
        out.push(((cp >> 18) | 0xf0) as u8);
        out.push((((cp >> 12) & 0x3f) | 0x80) as u8);
        out.push((((cp >> 6) & 0x3f) | 0x80) as u8);
        out.push(((cp & 0x3f) | 0x80) as u8);
    } else if cp < 0x4000000 {
        out.push(((cp >> 24) | 0xf8) as u8);
        out.push((((cp >> 18) & 0x3f) | 0x80) as u8);
        out.push((((cp >> 12) & 0x3f) | 0x80) as u8);
        out.push((((cp >> 6) & 0x3f) | 0x80) as u8);
        out.push(((cp & 0x3f) | 0x80) as u8);
    } else {
        out.push(((cp >> 30) | 0xfc) as u8);
        out.push((((cp >> 24) & 0x3f) | 0x80) as u8);
        out.push((((cp >> 18) & 0x3f) | 0x80) as u8);
        out.push((((cp >> 12) & 0x3f) | 0x80) as u8);
        out.push((((cp >> 6) & 0x3f) | 0x80) as u8);
        out.push(((cp & 0x3f) | 0x80) as u8);
    }
}

/// Port of `TrimSpaces`.
pub fn trim_spaces(text: &str) -> &str {
    text.trim_matches([' ', '\t', '\n', '\r'])
}

/// Port of `EqualsIgnoringCase` (ASCII case folding, as in the C locale).
pub fn equals_ignoring_case(a: &str, b: &str) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.as_bytes()
        .iter()
        .zip(b.as_bytes())
        .all(|(x, y)| x.eq_ignore_ascii_case(y))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_indices() {
        assert_eq!(
            format_text("{1} and {0}", &["zero", "one"]).unwrap(),
            "one and zero"
        );
        assert_eq!(format_text("no args", &[] as &[&str]).unwrap(), "no args");
        assert_eq!(format_text("{0:whatever}!", &[42]).unwrap(), "42!");
    }

    #[test]
    fn format_errors() {
        assert!(format_text("{0}", &[] as &[&str]).is_err());
        assert!(format_text("{x}", &[1]).is_err());
        assert!(format_text("{2}", &[1]).is_err());
        assert!(format_text("{0", &[1]).is_err());
    }

    #[test]
    fn split_semantics() {
        assert_eq!(split("a,b,c", ","), vec!["a", "b", "c"]);
        assert_eq!(split("a,", ","), vec!["a"]);
        assert_eq!(split(",a", ","), vec!["", "a"]);
        assert_eq!(split("a,,b", ","), vec!["a", "", "b"]);
        assert!(split("", ",").is_empty());
    }

    #[test]
    fn lines_semantics() {
        assert_eq!(split_into_lines("a\nb\n"), vec!["a", "b", ""]);
        assert_eq!(split_into_lines("a\r\nb"), vec!["a", "b"]);
    }

    #[test]
    fn control_chars() {
        assert_eq!(escape_control_characters("\u{0}\tX"), "<NUL>\tX");
    }

    #[test]
    fn utf8_roundtrip() {
        let s = "a\u{20ac}\u{1f600}";
        let mut out = Vec::new();
        let mut i = 0usize;
        while i < s.len() {
            let (cp, n) = get_code_point_from_utf8_string(s.as_bytes(), i);
            code_point_to_utf8(&mut out, cp);
            i += n;
        }
        assert_eq!(String::from_utf8(out).unwrap(), s);
    }

    #[test]
    fn case_fold() {
        assert!(equals_ignoring_case("OpenSpades", "openspades"));
        assert!(!equals_ignoring_case("a", "ab"));
    }
}
