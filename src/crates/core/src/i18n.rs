//! Port of the localization/catalog part of `Sources/Core/Strings.cpp`.
//!
//! The original loads gettext-style catalogs from
//! `Locales/<locale>/<domain>.po`, applies the `Plural-Forms` expression with a
//! small bytecode interpreter, and falls back to the untranslated string.
//!
//! The Rust port keeps the lookup API and the plural interpreter, but stores
//! catalogs as JSON. A catalog file is either
//!
//! * `Locales/<locale>/<domain>.json` (domain specific), or
//! * `Locales/<locale>.json` (a locale bundle; the existing
//!   `Resources/Locales/*.json` description files parse as empty catalogs).
//!
//! Both are read through [`crate::fs::read_all_bytes`] so the process file
//! manager controls resolution. Paths are relative to the file manager root
//! (`Resources` in the original tree).
//!
//! The C++ tree ships its translations as `Locales/<locale>/<domain>.po`
//! files; this port reads the JSON catalogs described below. The existing
//! `Resources/Locales/*.json` files only carry descriptions and therefore
//! parse as empty catalogs. A `.po` importer/conversion is not part of this
//! unit.
//!
//! The schema is:
//!
//! ```json
//! {
//!   "description": "Español (España)",
//!   "descriptionEnglish": "Spanish",
//!   "plural": "nplurals=2; plural=(n != 1);",
//!   "messages": {
//!     "Client\u0001{0} block": ["{0} bloque", "{0} bloques"],
//!     "$\u0001plain": "texto"
//!   },
//!   "entries": [
//!     { "context": "Main", "msgid": "Hello", "msgstr": "Hola" }
//!   ]
//! }
//! ```
//!
//! A key without the `\u0001` context separator gets the default context `$`,
//! matching the C++ catalog parser's default.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, OnceLock};

use serde::Deserialize;

use crate::debug::{self, LogLevel};
use crate::error::{CoreError, CoreResult};
use crate::fs;
use crate::settings;
use crate::strings::{self, ToStringValue};

/// The context/message separator used by the original catalog keys.
pub const KEY_SEPARATOR: char = '\u{1}';

/// The context used for messages without an explicit `msgctxt`.
pub const DEFAULT_CONTEXT: &str = "$";

fn raise(message: impl Into<String>) -> CoreError {
    CoreError::new("RuntimeError", message)
}

// ---------------------------------------------------------------------------
// Plural expression interpreter
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OpCode {
    Jump,
    JumpIfZero,
    Add,
    /// Kept for parity with the original opcode table. The original's
    /// `ParseFours` accidentally emits `Add` for binary `-` as well.
    #[allow(dead_code)]
    Subtract,
    Multiply,
    Divide,
    Modulus,
    Negate,
    ShiftLeft,
    ShiftRight,
    BitwiseAnd,
    BitwiseOr,
    BitwiseXor,
    BitwiseNot,
    And,
    Or,
    Not,
    Less,
    Greater,
    LessOrEqual,
    GreaterOrEqual,
    Equality,
    Inequality,
    LoadConstant,
    LoadParam,
}

#[derive(Debug, Clone, Copy)]
struct Instruction {
    op: OpCode,
    param1: u16,
    param2: u16,
    param3: u16,
}

const MAX_INSTRUCTIONS: usize = 30_000;

/// Port of the anonymous `PluralSelector` class in `Strings.cpp`.
///
/// The parser reproduces the original grammar and its quirks: binary `-` is
/// compiled as an addition, `~` performs a logical negation, and `!` performs a
/// bitwise complement. Those bugs never affect the shipped `Plural-Forms`
/// expressions but keeping them makes the port behaviorally identical.
#[derive(Debug, Clone)]
pub struct PluralSelector {
    ops: Vec<Instruction>,
    labels: Vec<Option<usize>>,
    num_registers: usize,
}

impl PluralSelector {
    /// Compiles a plural expression such as `(n != 1)`.
    pub fn new(expression: &str) -> CoreResult<Self> {
        let tokens = Tokenizer::tokenize(expression)?;
        let mut parser = Parser::new(expression, tokens);
        parser.parse_expression(0)?;
        if parser.pos < parser.tokens.len() {
            let token = parser.tokens[parser.pos].clone();
            return Err(parser.syntax_error_at_token(
                token.offset,
                token.text.len(),
                format!(
                    "Plural selector is invalid: unexpected token: '{}'",
                    token.text
                ),
            ));
        }
        if let Some(unbound) = parser.labels.iter().position(Option::is_none) {
            return Err(raise(format!(
                "Plural selector is invalid: unbound label {unbound}"
            )));
        }
        Ok(Self {
            ops: parser.ops,
            labels: parser.labels,
            num_registers: parser.num_registers,
        })
    }

    /// Port of `PluralSelector::Execute`.
    pub fn execute(&self, value: i32) -> CoreResult<i32> {
        let mut registers = vec![0i32; self.num_registers.max(1)];
        let mut ip = 0usize;

        while ip < self.ops.len() {
            let op = self.ops[ip];
            let p1 = op.param1 as usize;
            let p2 = op.param2 as usize;
            match op.op {
                OpCode::Jump => ip = self.label(op.param1)?,
                OpCode::JumpIfZero => {
                    if registers[p1] != 0 {
                        ip += 1;
                    } else {
                        ip = self.label(op.param2)?;
                    }
                }
                OpCode::Add => {
                    registers[p1] = registers[p1].wrapping_add(registers[p2]);
                    ip += 1;
                }
                OpCode::Subtract => {
                    registers[p1] = registers[p1].wrapping_sub(registers[p2]);
                    ip += 1;
                }
                OpCode::Multiply => {
                    registers[p1] = registers[p1].wrapping_mul(registers[p2]);
                    ip += 1;
                }
                OpCode::Divide => {
                    if registers[p2] == 0 {
                        return Err(raise(
                            "Error while executing plural selector: division by zero",
                        ));
                    }
                    registers[p1] = registers[p1].wrapping_div(registers[p2]);
                    ip += 1;
                }
                OpCode::Modulus => {
                    if registers[p2] == 0 {
                        return Err(raise(
                            "Error while executing plural selector: division by zero",
                        ));
                    }
                    registers[p1] = registers[p1].wrapping_rem(registers[p2]);
                    ip += 1;
                }
                OpCode::Negate => {
                    registers[p1] = registers[p1].wrapping_neg();
                    ip += 1;
                }
                OpCode::ShiftLeft => {
                    registers[p1] = registers[p1].wrapping_shl(registers[p2] as u32);
                    ip += 1;
                }
                OpCode::ShiftRight => {
                    registers[p1] = registers[p1].wrapping_shr(registers[p2] as u32);
                    ip += 1;
                }
                OpCode::BitwiseAnd => {
                    registers[p1] &= registers[p2];
                    ip += 1;
                }
                OpCode::BitwiseOr => {
                    registers[p1] |= registers[p2];
                    ip += 1;
                }
                OpCode::BitwiseXor => {
                    registers[p1] ^= registers[p2];
                    ip += 1;
                }
                OpCode::BitwiseNot => {
                    // Original bug: `reg = !reg`, a logical negation.
                    registers[p1] = i32::from(registers[p1] == 0);
                    ip += 1;
                }
                OpCode::And => {
                    registers[p1] = i32::from(registers[p1] != 0 && registers[p2] != 0);
                    ip += 1;
                }
                OpCode::Or => {
                    registers[p1] = i32::from(registers[p1] != 0 || registers[p2] != 0);
                    ip += 1;
                }
                OpCode::Not => {
                    // Original bug: `reg = ~reg`, a bitwise complement.
                    registers[p1] = !registers[p1];
                    ip += 1;
                }
                OpCode::Less => {
                    registers[p1] = i32::from(registers[p1] < registers[p2]);
                    ip += 1;
                }
                OpCode::Greater => {
                    registers[p1] = i32::from(registers[p1] > registers[p2]);
                    ip += 1;
                }
                OpCode::LessOrEqual => {
                    registers[p1] = i32::from(registers[p1] <= registers[p2]);
                    ip += 1;
                }
                OpCode::GreaterOrEqual => {
                    registers[p1] = i32::from(registers[p1] >= registers[p2]);
                    ip += 1;
                }
                OpCode::Equality => {
                    registers[p1] = i32::from(registers[p1] == registers[p2]);
                    ip += 1;
                }
                OpCode::Inequality => {
                    registers[p1] = i32::from(registers[p1] != registers[p2]);
                    ip += 1;
                }
                OpCode::LoadConstant => {
                    registers[p1] = (op.param2 as i32) | ((op.param3 as i32) << 16);
                    ip += 1;
                }
                OpCode::LoadParam => {
                    registers[p1] = value;
                    ip += 1;
                }
            }
        }

        Ok(registers[0])
    }

    fn label(&self, index: u16) -> CoreResult<usize> {
        self.labels
            .get(index as usize)
            .copied()
            .flatten()
            .ok_or_else(|| raise("Error while executing plural selector: unbound label"))
    }
}

#[derive(Debug, Clone)]
struct Token {
    text: String,
    offset: usize,
}

struct Tokenizer;

impl Tokenizer {
    /// Tokenization mirrors `StandardTokenizer` as used by the plural parser:
    /// numbers include '.', identifiers are ASCII alphanumerics/underscore,
    /// and every other character is a one-character token.
    fn tokenize(input: &str) -> CoreResult<Vec<Token>> {
        let bytes = input.as_bytes();
        let mut tokens = Vec::new();
        let mut pos = 0usize;

        while pos < bytes.len() {
            match bytes[pos] {
                b' ' | b'\n' | b'\r' | b'\t' => pos += 1,
                b'0'..=b'9' => {
                    let start = pos;
                    while pos < bytes.len() && (bytes[pos].is_ascii_digit() || bytes[pos] == b'.') {
                        pos += 1;
                    }
                    tokens.push(Token {
                        text: input[start..pos].to_owned(),
                        offset: start,
                    });
                }
                b'a'..=b'z' | b'A'..=b'Z' | b'_' => {
                    let start = pos;
                    while pos < bytes.len()
                        && (bytes[pos].is_ascii_alphanumeric() || bytes[pos] == b'_')
                    {
                        pos += 1;
                    }
                    tokens.push(Token {
                        text: input[start..pos].to_owned(),
                        offset: start,
                    });
                }
                _ => {
                    let start = pos;
                    // One byte; the caller's expressions are ASCII. Advance a
                    // full character for safety if a non-ASCII byte appears.
                    let ch = input[start..].chars().next().unwrap();
                    pos += ch.len_utf8();
                    tokens.push(Token {
                        text: ch.to_string(),
                        offset: start,
                    });
                }
            }
        }

        Ok(tokens)
    }
}

struct Parser<'a> {
    code: &'a str,
    tokens: Vec<Token>,
    pos: usize,
    ops: Vec<Instruction>,
    labels: Vec<Option<usize>>,
    num_registers: usize,
}

impl<'a> Parser<'a> {
    fn new(code: &'a str, tokens: Vec<Token>) -> Self {
        Self {
            code,
            tokens,
            pos: 0,
            ops: Vec::new(),
            labels: Vec::new(),
            num_registers: 0,
        }
    }

    fn token_text(&self) -> &str {
        self.tokens
            .get(self.pos)
            .map(|token| token.text.as_str())
            .unwrap_or("")
    }

    fn next_is(&self, text: &str) -> bool {
        self.tokens
            .get(self.pos + 1)
            .is_some_and(|token| token.text == text)
    }

    fn advance(&mut self) {
        if self.pos < self.tokens.len() {
            self.pos += 1;
        }
    }

    fn use_register(&mut self, register: usize) {
        if register + 1 > self.num_registers {
            self.num_registers = register + 1;
        }
    }

    fn define_label(&mut self) -> usize {
        self.labels.push(None);
        self.labels.len() - 1
    }

    fn mark_label(&mut self, label: usize) -> CoreResult<()> {
        if label >= self.labels.len() || self.labels[label].is_some() {
            return Err(raise("Plural selector is invalid: label defined twice"));
        }
        self.labels[label] = Some(self.ops.len());
        Ok(())
    }

    fn emit(&mut self, op: OpCode, p1: u16, p2: u16, p3: u16) -> CoreResult<()> {
        if self.ops.len() >= MAX_INSTRUCTIONS {
            return Err(raise(
                "Plural selector is too complex (instruction count limit exceeded)",
            ));
        }
        self.ops.push(Instruction {
            op,
            param1: p1,
            param2: p2,
            param3: p3,
        });
        Ok(())
    }

    fn syntax_error_at_token(
        &self,
        offset: usize,
        length: usize,
        message: impl AsRef<str>,
    ) -> CoreError {
        let code_len = self.code.len();
        let trim_start = clamp_boundary_down(self.code, offset.saturating_sub(20));
        let trim_end = clamp_boundary_up(
            self.code,
            (offset + length).saturating_add(20).min(code_len),
        );

        let mut diagnostic = String::from("  ");
        if trim_start > 0 {
            diagnostic.push_str("... ");
        }
        diagnostic.push_str(&self.code[trim_start..trim_end]);
        if trim_end < code_len {
            diagnostic.push_str(" ...");
        }
        diagnostic.push_str("\n  ");
        if trim_start > 0 {
            diagnostic.push_str("    ");
        }
        diagnostic.push_str(&" ".repeat(offset.saturating_sub(trim_start)));
        diagnostic.push_str(&"^".repeat(length));

        raise(format!(
            "Plural selector is invalid: {}\n{}",
            message.as_ref(),
            diagnostic
        ))
    }

    fn parse_expression(&mut self, out_register: usize) -> CoreResult<()> {
        self.use_register(out_register);
        self.parse_logical(out_register)?;

        if self.token_text() == "?" {
            self.advance();
            let false_label = self.define_label();
            let end_label = self.define_label();
            self.emit(
                OpCode::JumpIfZero,
                out_register as u16,
                false_label as u16,
                0,
            )?;

            self.parse_expression(out_register)?;
            self.emit(OpCode::Jump, end_label as u16, 0, 0)?;

            if self.token_text() != ":" {
                let token = self.current_token();
                return Err(self.syntax_error_at_token(
                    token.offset,
                    token.text.len(),
                    format!("Unexpected token '{}': ':' expected", token.text),
                ));
            }
            self.advance();

            self.mark_label(false_label)?;
            self.parse_expression(out_register)?;
            self.mark_label(end_label)?;
        }

        Ok(())
    }

    fn parse_logical(&mut self, out_register: usize) -> CoreResult<()> {
        self.use_register(out_register);
        self.parse_logical_term(out_register)?;
        while self.token_text() == "|" && self.next_is("|") {
            self.advance();
            self.advance();
            self.parse_logical_term(out_register + 1)?;
            self.emit(
                OpCode::Or,
                out_register as u16,
                (out_register + 1) as u16,
                0,
            )?;
        }
        Ok(())
    }

    fn parse_logical_term(&mut self, out_register: usize) -> CoreResult<()> {
        self.use_register(out_register);
        self.parse_bitwise_logical(out_register)?;
        while self.token_text() == "&" && self.next_is("&") {
            self.advance();
            self.advance();
            self.parse_bitwise_logical(out_register + 1)?;
            self.emit(
                OpCode::And,
                out_register as u16,
                (out_register + 1) as u16,
                0,
            )?;
        }
        Ok(())
    }

    fn parse_bitwise_logical(&mut self, out_register: usize) -> CoreResult<()> {
        self.use_register(out_register);
        self.parse_bitwise_xor(out_register)?;
        while self.token_text() == "|" && !self.next_is("|") {
            self.advance();
            self.parse_bitwise_xor(out_register + 1)?;
            self.emit(
                OpCode::BitwiseOr,
                out_register as u16,
                (out_register + 1) as u16,
                0,
            )?;
        }
        Ok(())
    }

    fn parse_bitwise_xor(&mut self, out_register: usize) -> CoreResult<()> {
        self.use_register(out_register);
        self.parse_bitwise_term(out_register)?;
        while self.token_text() == "^" {
            self.advance();
            self.parse_bitwise_term(out_register + 1)?;
            self.emit(
                OpCode::BitwiseXor,
                out_register as u16,
                (out_register + 1) as u16,
                0,
            )?;
        }
        Ok(())
    }

    fn parse_bitwise_term(&mut self, out_register: usize) -> CoreResult<()> {
        self.use_register(out_register);
        self.parse_equality(out_register)?;
        while self.token_text() == "&" && !self.next_is("&") {
            self.advance();
            self.parse_equality(out_register + 1)?;
            self.emit(
                OpCode::BitwiseAnd,
                out_register as u16,
                (out_register + 1) as u16,
                0,
            )?;
        }
        Ok(())
    }

    fn parse_equality(&mut self, out_register: usize) -> CoreResult<()> {
        self.use_register(out_register);
        self.parse_comparison(out_register)?;
        loop {
            let token = self.token_text().to_owned();
            match token.as_str() {
                "=" => {
                    if !self.next_is("=") {
                        break;
                    }
                    self.advance();
                    self.advance();
                    self.parse_comparison(out_register + 1)?;
                    self.emit(
                        OpCode::Equality,
                        out_register as u16,
                        (out_register + 1) as u16,
                        0,
                    )?;
                }
                "!" => {
                    if !self.next_is("=") {
                        break;
                    }
                    self.advance();
                    self.advance();
                    self.parse_comparison(out_register + 1)?;
                    self.emit(
                        OpCode::Inequality,
                        out_register as u16,
                        (out_register + 1) as u16,
                        0,
                    )?;
                }
                _ => break,
            }
        }
        Ok(())
    }

    fn parse_comparison(&mut self, out_register: usize) -> CoreResult<()> {
        self.use_register(out_register);
        self.parse_shifts(out_register)?;
        loop {
            let token = self.token_text().to_owned();
            match token.as_str() {
                "<" => {
                    self.advance();
                    if self.token_text() == "=" {
                        self.advance();
                        self.parse_shifts(out_register + 1)?;
                        self.emit(
                            OpCode::LessOrEqual,
                            out_register as u16,
                            (out_register + 1) as u16,
                            0,
                        )?;
                    } else {
                        self.parse_shifts(out_register + 1)?;
                        self.emit(
                            OpCode::Less,
                            out_register as u16,
                            (out_register + 1) as u16,
                            0,
                        )?;
                    }
                }
                ">" => {
                    self.advance();
                    if self.token_text() == "=" {
                        self.advance();
                        self.parse_shifts(out_register + 1)?;
                        self.emit(
                            OpCode::GreaterOrEqual,
                            out_register as u16,
                            (out_register + 1) as u16,
                            0,
                        )?;
                    } else {
                        self.parse_shifts(out_register + 1)?;
                        self.emit(
                            OpCode::Greater,
                            out_register as u16,
                            (out_register + 1) as u16,
                            0,
                        )?;
                    }
                }
                _ => break,
            }
        }
        Ok(())
    }

    fn parse_shifts(&mut self, out_register: usize) -> CoreResult<()> {
        self.use_register(out_register);
        self.parse_fours(out_register)?;
        loop {
            let token = self.token_text().to_owned();
            match token.as_str() {
                "<" if self.next_is("<") => {
                    self.advance();
                    self.advance();
                    self.parse_fours(out_register + 1)?;
                    self.emit(
                        OpCode::ShiftLeft,
                        out_register as u16,
                        (out_register + 1) as u16,
                        0,
                    )?;
                }
                ">" if self.next_is(">") => {
                    self.advance();
                    self.advance();
                    self.parse_fours(out_register + 1)?;
                    self.emit(
                        OpCode::ShiftRight,
                        out_register as u16,
                        (out_register + 1) as u16,
                        0,
                    )?;
                }
                _ => break,
            }
        }
        Ok(())
    }

    fn parse_fours(&mut self, out_register: usize) -> CoreResult<()> {
        self.use_register(out_register);
        self.parse_term(out_register)?;
        loop {
            let token = self.token_text().to_owned();
            match token.as_str() {
                "+" => {
                    self.advance();
                    self.parse_term(out_register + 1)?;
                    self.emit(
                        OpCode::Add,
                        out_register as u16,
                        (out_register + 1) as u16,
                        0,
                    )?;
                }
                "-" => {
                    // Original bug: binary '-' emits `Add`, not `Subtract`.
                    self.advance();
                    self.parse_term(out_register + 1)?;
                    self.emit(
                        OpCode::Add,
                        out_register as u16,
                        (out_register + 1) as u16,
                        0,
                    )?;
                }
                _ => break,
            }
        }
        Ok(())
    }

    fn parse_term(&mut self, out_register: usize) -> CoreResult<()> {
        self.use_register(out_register);
        self.parse_value(out_register)?;
        loop {
            let token = self.token_text().to_owned();
            let op = match token.as_str() {
                "*" => OpCode::Multiply,
                "/" => OpCode::Divide,
                "%" => OpCode::Modulus,
                _ => break,
            };
            self.advance();
            self.parse_value(out_register + 1)?;
            self.emit(op, out_register as u16, (out_register + 1) as u16, 0)?;
        }
        Ok(())
    }

    fn parse_value(&mut self, out_register: usize) -> CoreResult<()> {
        self.use_register(out_register);

        let token = self.token_text().to_owned();
        match token.as_str() {
            "+" => {
                self.advance();
                self.parse_value(out_register)
            }
            "-" => {
                self.advance();
                self.parse_value(out_register)?;
                self.emit(OpCode::Negate, out_register as u16, 0, 0)
            }
            "!" => {
                self.advance();
                self.parse_value(out_register)?;
                self.emit(OpCode::Not, out_register as u16, 0, 0)
            }
            "~" => {
                self.advance();
                self.parse_value(out_register)?;
                self.emit(OpCode::BitwiseNot, out_register as u16, 0, 0)
            }
            "n" => {
                self.advance();
                self.emit(OpCode::LoadParam, out_register as u16, 0, 0)
            }
            "(" => {
                self.advance();
                self.parse_expression(out_register)?;
                if self.token_text() != ")" {
                    let token = self.current_token();
                    return Err(self.syntax_error_at_token(
                        token.offset,
                        token.text.len(),
                        "open parenthesis",
                    ));
                }
                self.advance();
                Ok(())
            }
            "" => {
                let token = self.current_token();
                Err(self.syntax_error_at_token(token.offset, 0, "unexpected EOF"))
            }
            _ => {
                let token = self.current_token();
                let value = parse_integer_prefix(&token.text).ok_or_else(|| {
                    self.syntax_error_at_token(
                        token.offset,
                        token.text.len(),
                        format!("failed to parse literal '{}' as integer", token.text),
                    )
                })?;
                self.advance();
                self.emit(
                    OpCode::LoadConstant,
                    out_register as u16,
                    (value & 0xffff) as u16,
                    ((value >> 16) & 0xffff) as u16,
                )
            }
        }
    }

    fn current_token(&self) -> Token {
        self.tokens.get(self.pos).cloned().unwrap_or(Token {
            text: String::new(),
            offset: self.code.len(),
        })
    }
}

fn clamp_boundary_down(text: &str, mut index: usize) -> usize {
    index = index.min(text.len());
    while index > 0 && !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

fn clamp_boundary_up(text: &str, mut index: usize) -> usize {
    index = index.min(text.len());
    while index < text.len() && !text.is_char_boundary(index) {
        index += 1;
    }
    index
}

/// `std::stol` accepts a numeric prefix (so `1.5` becomes 1) and throws when
/// no digits follow an optional sign.
fn parse_integer_prefix(text: &str) -> Option<i64> {
    let bytes = text.as_bytes();
    let mut index = 0usize;
    while index < bytes.len() && bytes[index].is_ascii_whitespace() {
        index += 1;
    }
    let mut negative = false;
    if index < bytes.len() && (bytes[index] == b'+' || bytes[index] == b'-') {
        negative = bytes[index] == b'-';
        index += 1;
    }
    let start = index;
    let mut value: i64 = 0;
    while index < bytes.len() && bytes[index].is_ascii_digit() {
        value = value
            .checked_mul(10)?
            .checked_add((bytes[index] - b'0') as i64)?;
        index += 1;
    }
    if index == start {
        return None;
    }
    Some(if negative { -value } else { value })
}

// ---------------------------------------------------------------------------
// Catalogs
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct CatalogFile {
    #[serde(default)]
    description: Option<String>,
    #[serde(default, rename = "descriptionEnglish")]
    description_english: Option<String>,
    #[serde(default, alias = "plural-forms", alias = "plural_forms")]
    plural: Option<String>,
    #[serde(default, alias = "catalog")]
    messages: BTreeMap<String, MessageValue>,
    #[serde(default)]
    entries: Vec<CatalogEntryFile>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum MessageValue {
    Single(String),
    Many(Vec<String>),
}

#[derive(Debug, Deserialize)]
struct CatalogEntryFile {
    #[serde(default, alias = "ctx")]
    context: Option<String>,
    #[serde(alias = "id", alias = "text")]
    msgid: String,
    #[serde(alias = "translations", alias = "str")]
    msgstr: MessageValue,
}

/// Port of `CatalogOfLanguage`.
#[derive(Debug, Default)]
pub struct CatalogOfLanguage {
    description: Option<String>,
    description_english: Option<String>,
    entries: HashMap<(String, i32), String>,
    selector: Option<PluralSelector>,
}

impl CatalogOfLanguage {
    /// Parses an in-memory JSON catalog.
    pub fn from_json(json: &str) -> CoreResult<Self> {
        Self::from_json_bytes(json.as_bytes())
    }

    /// Parses a JSON catalog read from the file manager.
    pub fn from_json_bytes(bytes: &[u8]) -> CoreResult<Self> {
        let file: CatalogFile = serde_json::from_slice(bytes)
            .map_err(|error| raise(format!("Failed to parse catalog JSON: {error}")))?;

        let selector = match file.plural.as_deref() {
            Some(value) => parse_plural_forms(value)?,
            None => None,
        };

        let mut catalog = Self {
            description: file.description,
            description_english: file.description_english,
            entries: HashMap::new(),
            selector,
        };

        for (key, value) in file.messages {
            catalog.add_message_value(&normalize_catalog_key(&key), value);
        }
        for entry in file.entries {
            let context = entry.context.unwrap_or_else(|| DEFAULT_CONTEXT.to_owned());
            let key = format!("{context}{KEY_SEPARATOR}{}", entry.msgid);
            catalog.add_message_value(&key, entry.msgstr);
        }

        Ok(catalog)
    }

    fn add_message_value(&mut self, key: &str, value: MessageValue) {
        match value {
            MessageValue::Single(text) => self.add(key, 0, text),
            MessageValue::Many(texts) => {
                for (index, text) in texts.into_iter().enumerate() {
                    self.add(key, index as i32, text);
                }
            }
        }
    }

    /// Port of `CatalogOfLanguage::Add`.
    pub fn add(&mut self, key: impl Into<String>, plural_id: i32, text: impl Into<String>) {
        self.entries.insert((key.into(), plural_id), text.into());
    }

    /// Port of `CatalogOfLanguage::Find`.
    ///
    /// Returns `None` when the key is absent. A missing plural form falls back
    /// to form 0.
    pub fn find(&self, key: &str, num: i32) -> CoreResult<Option<&str>> {
        if self.entries.is_empty() {
            return Ok(None);
        }

        let plural_id = match &self.selector {
            Some(selector) => selector.execute(num)?,
            None => 0,
        };

        let key = (key.to_owned(), plural_id);
        if let Some(text) = self.entries.get(&key) {
            return Ok(Some(text));
        }

        let key0 = (key.0, 0);
        Ok(self.entries.get(&key0).map(String::as_str))
    }

    /// The plural selector parsed from `Plural-Forms`.
    pub fn selector(&self) -> Option<&PluralSelector> {
        self.selector.as_ref()
    }

    pub fn description(&self) -> Option<&str> {
        self.description.as_deref()
    }

    pub fn description_english(&self) -> Option<&str> {
        self.description_english.as_deref()
    }
}

fn normalize_catalog_key(key: &str) -> String {
    if key.contains(KEY_SEPARATOR) {
        key.to_owned()
    } else {
        format!("{DEFAULT_CONTEXT}{KEY_SEPARATOR}{key}")
    }
}

/// Parses a `Plural-Forms` value. Accepts a bare expression, a PO-style
/// `nplurals=..; plural=..;` line, or the same with a `Plural-Forms:` prefix.
fn parse_plural_forms(value: &str) -> CoreResult<Option<PluralSelector>> {
    let value = value.trim();
    if value.is_empty() {
        return Ok(None);
    }

    let value = if value
        .get(..13)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("Plural-Forms:"))
    {
        value[13..].trim()
    } else {
        value
    };

    for item in value.split(';') {
        let Some((key, expression)) = item.split_once('=') else {
            continue;
        };
        if strings::equals_ignoring_case(strings::trim_spaces(key), "plural") {
            let expression = strings::trim_spaces(expression);
            if expression.is_empty() {
                return Err(raise("Plural selector is invalid: empty expression"));
            }
            return PluralSelector::new(expression).map(Some);
        }
    }

    // A header without a `plural=` item (for example only `nplurals=1;`)
    // leaves the selector unset in the original instead of being parsed as an
    // expression.
    if value.contains(';') {
        return Ok(None);
    }

    PluralSelector::new(value).map(Some)
}

// ---------------------------------------------------------------------------
// Domains and file loading
// ---------------------------------------------------------------------------

/// Port of `CatalogDomain`.
#[derive(Debug)]
pub struct CatalogDomain {
    name: String,
    langs: Mutex<HashMap<String, Option<Arc<CatalogOfLanguage>>>>,
}

impl CatalogDomain {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            langs: Mutex::new(HashMap::new()),
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Port of `CatalogDomain::operator[]`.
    pub fn catalog(&self, locale: &str) -> Option<Arc<CatalogOfLanguage>> {
        if let Some(cached) = self.langs.lock().unwrap().get(locale) {
            return cached.clone();
        }

        let catalog = self.load_catalog(locale);
        self.langs
            .lock()
            .unwrap()
            .insert(locale.to_owned(), catalog.clone());
        catalog
    }

    fn load_catalog(&self, locale: &str) -> Option<Arc<CatalogOfLanguage>> {
        if locale.is_empty() {
            return None;
        }

        let domain_path = format!("Locales/{locale}/{}.json", self.name);
        let bundle_path = format!("Locales/{locale}.json");
        let path = if fs::file_exists(&domain_path) {
            domain_path
        } else if fs::file_exists(&bundle_path) {
            bundle_path
        } else {
            debug::log_message(
                file!(),
                line!(),
                format!(
                    "Catalog file '{}' not found (locale='{}', domain='{}')",
                    domain_path, locale, self.name
                ),
            );
            return None;
        };

        match fs::read_all_bytes(&path) {
            Ok(bytes) => match CatalogOfLanguage::from_json_bytes(&bytes) {
                Ok(catalog) => {
                    debug::log_message(file!(), line!(), format!("Catalog file '{path}' loaded"));
                    Some(Arc::new(catalog))
                }
                Err(error) => {
                    debug::log_message_with_level(
                        LogLevel::Warning,
                        file!(),
                        line!(),
                        format!("Failed to load the catalog file '{path}': {error}"),
                    );
                    None
                }
            },
            Err(error) => {
                debug::log_message_with_level(
                    LogLevel::Warning,
                    file!(),
                    line!(),
                    format!("Failed to load the catalog file '{path}': {error}"),
                );
                None
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Process-wide localization state (`LoadCurrentLocale` etc.)
// ---------------------------------------------------------------------------

#[derive(Default)]
struct LocalizationState {
    current_locale_region: String,
    current_locale: String,
    last_locale: String,
    domains: HashMap<String, Arc<CatalogDomain>>,
    language_catalogs: HashMap<String, Option<Arc<CatalogOfLanguage>>>,
}

fn state() -> &'static Mutex<LocalizationState> {
    static STATE: OnceLock<Mutex<LocalizationState>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(LocalizationState::default()))
}

/// Returns the locale selected by the process environment, mirroring
/// `setlocale(LC_ALL, "")` / `setlocale(LC_MESSAGES, nullptr)`.
pub fn user_locale() -> String {
    for name in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(value) = std::env::var(name) {
            if !value.is_empty() {
                return value;
            }
        }
    }
    "C".to_owned()
}

/// Normalizes an explicit locale name and splits it into `(region, language)`.
///
/// `en_us` maps to the default locale, which is represented by two empty
/// strings; [`get_current_locale_and_region`] reports it as `en_us`.
pub fn normalize_locale(locale: &str) -> (String, String) {
    let mut normalized = String::with_capacity(locale.len());
    for ch in locale.chars() {
        let ch = ch.to_ascii_lowercase();
        normalized.push(if ch == '-' { '_' } else { ch });
    }

    if normalized == "en_us" {
        return (String::new(), String::new());
    }

    let region = normalized.clone();
    let language = match normalized.find('_') {
        Some(index) => normalized[..index].to_owned(),
        None => normalized,
    };
    (region, language)
}

/// Port of `LoadCurrentLocale`.
pub fn load_current_locale() {
    let locale_setting = settings::define_setting("core_locale", "");
    let locale = locale_setting.get_string();

    let mut state = state().lock().unwrap();
    if locale == state.last_locale {
        return;
    }

    state.last_locale = locale.clone();
    state.language_catalogs.clear();

    let mut locale = locale;
    if locale.is_empty() {
        locale = user_locale();
        if let Some(index) = locale.find('.') {
            locale.truncate(index);
        }
    }

    let (region, language) = normalize_locale(&locale);
    state.current_locale_region = region;
    state.current_locale = language;
}

/// Port of `GetCurrentLocaleAndRegion`.
pub fn get_current_locale_and_region() -> String {
    load_current_locale();
    let state = state().lock().unwrap();
    if state.current_locale_region.is_empty() {
        "en_us".to_owned()
    } else {
        state.current_locale_region.clone()
    }
}

fn get_domain(name: &str) -> Arc<CatalogDomain> {
    let mut state = state().lock().unwrap();
    state
        .domains
        .entry(name.to_owned())
        .or_insert_with(|| Arc::new(CatalogDomain::new(name)))
        .clone()
}

fn get_catalog_of_language(domain_name: &str) -> Option<Arc<CatalogOfLanguage>> {
    load_current_locale();

    let (region, language, domain) = {
        let state = state().lock().unwrap();
        if let Some(cached) = state.language_catalogs.get(domain_name) {
            return cached.clone();
        }
        let region = state.current_locale_region.clone();
        let language = state.current_locale.clone();
        drop(state);
        (region, language, get_domain(domain_name))
    };

    let mut catalog = None;
    if !region.is_empty() {
        catalog = domain.catalog(&region);
    }
    if catalog.is_none() && !language.is_empty() && language != region {
        catalog = domain.catalog(&language);
    }

    if catalog.is_none() {
        if !region.is_empty() {
            debug::log_message(
                file!(),
                line!(),
                format!(
                    "Catalog file for the locale '{}' was not found. (domain='{}')",
                    region, domain_name
                ),
            );
        }
        debug::log_message(
            file!(),
            line!(),
            format!("Using the default locale. (domain='{domain_name}')"),
        );
    }

    state()
        .lock()
        .unwrap()
        .language_catalogs
        .insert(domain_name.to_owned(), catalog.clone());
    catalog
}

/// Port of `GetTextRaw`. Returns the translated text, or `text` itself when no
/// catalog/entry exists.
pub fn try_get_text_raw(domain: &str, ctx: &str, text: &str, plural: i32) -> CoreResult<String> {
    let catalog = match get_catalog_of_language(domain) {
        Some(catalog) => catalog,
        None => return Ok(text.to_owned()),
    };

    let key = format!("{ctx}{KEY_SEPARATOR}{text}");
    match catalog.find(&key, plural)? {
        Some(translated) => Ok(translated.to_owned()),
        None => Ok(text.to_owned()),
    }
}

/// Port of `GetTextRaw`; plural-selector failures fall back to the original
/// text instead of propagating an error.
pub fn get_text_raw(domain: &str, ctx: &str, text: &str, plural: i32) -> String {
    try_get_text_raw(domain, ctx, text, plural).unwrap_or_else(|error| {
        debug::log_message_with_level(
            LogLevel::Warning,
            file!(),
            line!(),
            format!("Failed to select plural form: {error}"),
        );
        text.to_owned()
    })
}

/// Port of `GetTextRawPlural`.
pub fn try_get_text_raw_plural(
    domain: &str,
    ctx: &str,
    text: &str,
    text_plural: &str,
    plural: i32,
) -> CoreResult<String> {
    let catalog = match get_catalog_of_language(domain) {
        Some(catalog) => catalog,
        None => {
            return Ok(if plural == 1 { text } else { text_plural }.to_owned());
        }
    };

    let key = format!("{ctx}{KEY_SEPARATOR}{text}");
    match catalog.find(&key, plural)? {
        Some(translated) => Ok(translated.to_owned()),
        None => Ok(if plural == 1 { text } else { text_plural }.to_owned()),
    }
}

/// Port of `GetTextRawPlural`; plural-selector failures fall back to the
/// untranslated singular/plural strings.
pub fn get_text_raw_plural(
    domain: &str,
    ctx: &str,
    text: &str,
    text_plural: &str,
    plural: i32,
) -> String {
    try_get_text_raw_plural(domain, ctx, text, text_plural, plural).unwrap_or_else(|error| {
        debug::log_message_with_level(
            LogLevel::Warning,
            file!(),
            line!(),
            format!("Failed to select plural form: {error}"),
        );
        if plural == 1 { text } else { text_plural }.to_owned()
    })
}

/// Formats a translated string. This is the Rust equivalent of `_Tr`.
pub fn get_text<T: ToStringValue>(
    domain: &str,
    ctx: &str,
    text: &str,
    plural: i32,
    args: &[T],
) -> CoreResult<String> {
    let translated = try_get_text_raw(domain, ctx, text, plural)?;
    strings::format_text(&translated, args)
}

/// Formats a translated singular/plural string. Rust equivalent of `_TrN`.
pub fn get_text_plural<T: ToStringValue>(
    domain: &str,
    ctx: &str,
    text: &str,
    text_plural: &str,
    plural: i32,
    args: &[T],
) -> CoreResult<String> {
    let translated = try_get_text_raw_plural(domain, ctx, text, text_plural, plural)?;
    strings::format_text(&translated, args)
}

/// Port of `CatalogDomainHandle`.
#[derive(Debug, Clone)]
pub struct CatalogDomainHandle {
    domain: String,
}

impl CatalogDomainHandle {
    pub fn new(domain: impl Into<String>) -> Self {
        Self {
            domain: domain.into(),
        }
    }

    pub fn domain(&self) -> &str {
        &self.domain
    }

    /// Port of `CatalogDomainHandle::Get`.
    pub fn get(&self, ctx: &str, text: &str, plural: i32) -> String {
        get_text_raw(&self.domain, ctx, text, plural)
    }

    /// Port of `CatalogDomainHandle::GetPlural`.
    pub fn get_plural(&self, ctx: &str, text: &str, text_plural: &str, plural: i32) -> String {
        get_text_raw_plural(&self.domain, ctx, text, text_plural, plural)
    }
}

/// The original's `defaultDomain` (`openspades`).
pub fn default_domain() -> CatalogDomainHandle {
    CatalogDomainHandle::new("openspades")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plural_ids(selector: &PluralSelector, values: &[i32]) -> Vec<i32> {
        values
            .iter()
            .map(|value| selector.execute(*value).unwrap())
            .collect()
    }

    #[test]
    fn locale_normalization_matches_cpp() {
        assert_eq!(
            normalize_locale("es-ES"),
            ("es_es".to_owned(), "es".to_owned())
        );
        assert_eq!(normalize_locale("ja"), ("ja".to_owned(), "ja".to_owned()));
        assert_eq!(normalize_locale("en-US"), (String::new(), String::new()));
        assert_eq!(normalize_locale(""), (String::new(), String::new()));
    }

    #[test]
    fn plural_english_and_japanese() {
        let english = PluralSelector::new("(n != 1)").unwrap();
        assert_eq!(plural_ids(&english, &[0, 1, 2]), vec![1, 0, 1]);

        let japanese = PluralSelector::new("0").unwrap();
        assert_eq!(plural_ids(&japanese, &[0, 1, 2, 100]), vec![0, 0, 0, 0]);
    }

    #[test]
    fn plural_russian_expression() {
        // The exact expression shipped in Resources/Locales/ru/openspades.po.
        let expression = "((n%10==1 && n%100!=11) ? 0 : \
                          ((n%10 >= 2 && n%10 <=4 && (n%100 < 12 || n%100 > 14)) ? 1 : \
                          ((n%10 == 0 || (n%10 >= 5 && n%10 <=9)) || \
                          (n%100 >= 11 && n%100 <= 14)) ? 2 : 3))";
        let selector = PluralSelector::new(expression).unwrap();
        assert_eq!(
            plural_ids(&selector, &[1, 2, 4, 5, 11, 21, 22, 25, 111]),
            vec![0, 1, 1, 2, 2, 0, 1, 2, 2]
        );
    }

    #[test]
    fn plural_ternary_and_arithmetic() {
        let selector = PluralSelector::new("n == 1 ? 0 : n < 5 ? 1 : 2").unwrap();
        assert_eq!(
            plural_ids(&selector, &[1, 2, 4, 5, 100]),
            vec![0, 1, 1, 2, 2]
        );

        let selector = PluralSelector::new("n % 10").unwrap();
        assert_eq!(plural_ids(&selector, &[0, 3, 10, 27]), vec![0, 3, 0, 7]);
    }

    #[test]
    fn plural_parse_and_execute_errors() {
        assert!(PluralSelector::new("n +").is_err());
        assert!(PluralSelector::new("(n").is_err());
        assert!(PluralSelector::new("n n").is_err());

        let selector = PluralSelector::new("n / 0").unwrap();
        let error = selector.execute(3).unwrap_err();
        assert!(error.message().contains("division by zero"));
    }

    #[test]
    fn catalog_lookup_from_in_memory_json() {
        let json = r#"{
            "description": "Test language",
            "descriptionEnglish": "Test",
            "plural": "nplurals=2; plural=(n != 1);",
            "messages": {
                "Client\u0001{0} block": ["{0} bloque", "{0} bloques"],
                "$\u0001plain": "texto llano",
                "Client\u0001single only": "solo"
            },
            "entries": [
                { "context": "Main", "msgid": "Hello", "msgstr": "Hola" },
                { "ctx": "Main", "id": "Bye", "str": ["Adiós", "Adioses"] }
            ]
        }"#;

        let catalog = CatalogOfLanguage::from_json(json).unwrap();
        assert_eq!(catalog.description(), Some("Test language"));
        assert_eq!(catalog.description_english(), Some("Test"));

        assert_eq!(
            catalog.find("Client\u{1}{0} block", 1).unwrap(),
            Some("{0} bloque")
        );
        assert_eq!(
            catalog.find("Client\u{1}{0} block", 2).unwrap(),
            Some("{0} bloques")
        );
        // Keys without a context use the default context `$`.
        assert_eq!(catalog.find("$\u{1}plain", 1).unwrap(), Some("texto llano"));
        assert_eq!(catalog.find("Main\u{1}Hello", 1).unwrap(), Some("Hola"));
        assert_eq!(catalog.find("Main\u{1}Bye", 2).unwrap(), Some("Adioses"));

        // A missing plural form falls back to form 0.
        assert_eq!(
            catalog.find("Client\u{1}single only", 2).unwrap(),
            Some("solo")
        );
        assert_eq!(catalog.find("missing", 0).unwrap(), None);
    }

    #[test]
    fn catalog_without_plural_selector_uses_form_zero() {
        let catalog =
            CatalogOfLanguage::from_json(r#"{"messages": {"$\u0001one": ["uno", "unos"]}}"#)
                .unwrap();
        assert_eq!(catalog.find("$\u{1}one", 17).unwrap(), Some("uno"));
    }

    #[test]
    fn plural_header_parsing_accepts_po_style() {
        let selector = parse_plural_forms("nplurals=2; plural=(n != 1);")
            .unwrap()
            .unwrap();
        assert_eq!(plural_ids(&selector, &[1, 2]), vec![0, 1]);

        let selector = parse_plural_forms("Plural-Forms: nplurals=2; plural=(n > 1);")
            .unwrap()
            .unwrap();
        assert_eq!(plural_ids(&selector, &[1, 2]), vec![0, 1]);

        // A bare expression that happens to contain '=' is not mistaken for a
        // header.
        let selector = parse_plural_forms("(n == 1)").unwrap().unwrap();
        assert_eq!(plural_ids(&selector, &[1, 2]), vec![1, 0]);

        // A header without a `plural=` item leaves the selector unset.
        assert!(parse_plural_forms("nplurals=1;").unwrap().is_none());
    }

    #[test]
    fn metadata_bundle_parses_as_empty_catalog() {
        // The shipped `Resources/Locales/*.json` files have this shape.
        let catalog = CatalogOfLanguage::from_json(
            r#"{
                "descriptionEnglish": "Spanish",
                "description": "Español (España)"
            }"#,
        )
        .unwrap();
        assert_eq!(catalog.description_english(), Some("Spanish"));
        assert_eq!(catalog.description(), Some("Español (España)"));
        assert!(catalog.find("$\u{1}missing", 1).unwrap().is_none());
    }

    #[test]
    fn domain_cache_returns_none_for_missing_locale() {
        // No file manager is configured in this test; a missing locale must
        // simply yield no catalog, not panic.
        let domain = CatalogDomain::new("openspades");
        assert!(domain.catalog("").is_none());
    }
}
