//! Core deserializer state and serde `Deserializer` implementation.

use serde::de::{self, Unexpected, Visitor};

use super::{
    access::{EnumMapAccess, MapAccess, SeqAccess, UnitVariantAccess},
    error::{error_at, invalid_number, invalid_type_value, is_token_boundary, is_ws},
    number::{
        scan_number_at, visit_any_number, visit_f32_target, visit_integer_target,
        visit_scalar_number_target,
    },
};
use crate::{
    Error, ErrorKind, MAX_DEPTH, Result, Str, Value,
    parser::{
        number::{self, Num, NumberKind},
        scan,
        stage1::is_token_byte,
    },
};

/// A bare keyword literal.
#[derive(Clone, Copy)]
enum Literal {
    Null,
    Bool(bool),
}

/// Little-endian low-word encodings of the accepted boolean spellings.
const TRUE_BYTES: u32 = u32::from_le_bytes(*b"true");
const FALSE_BYTES: u64 = u64::from_le_bytes(*b"false\0\0\0");

/// Whether `b` can start a number token. The `'-'..='9'` range also admits
/// `.`, which the scanner rejects with `InvalidNumber`; `/` is excluded so it
/// stays a syntax error.
#[inline]
const fn is_number_start(b: u8) -> bool {
    b.wrapping_sub(b'-') <= 12 && b != b'/'
}

pub(super) struct Deserializer<'de> {
    pub(super) bytes: &'de [u8],
    pub(super) pos: usize,
    depth: usize,
}

impl<'de> Deserializer<'de> {
    pub(super) fn new(bytes: &'de [u8]) -> Self {
        Self {
            bytes,
            pos: 0,
            depth: 0,
        }
    }

    #[cold]
    #[inline(never)]
    pub(super) fn locate(&self, err: Error) -> Error {
        err.with_location(self.bytes, self.pos)
    }

    #[inline]
    pub(super) fn skip_ws(&mut self) {
        let _ = self.peek_non_ws();
    }

    /// Advance past JSON whitespace and return the next byte, or `None` at
    /// end of input, probing non-whitespace bytes directly.
    #[inline]
    pub(super) fn peek_non_ws(&mut self) -> Option<u8> {
        let bytes = self.bytes;
        let len = bytes.len();
        let mut i = self.pos;
        if i >= len {
            return None;
        }
        // SAFETY: `i < len`, and every later read follows the same bound.
        let b = unsafe { *bytes.get_unchecked(i) };
        if b > b' ' {
            return Some(b);
        }
        if !is_ws(b) {
            return Some(b);
        }
        i += 1;
        while i < len {
            let b = unsafe { *bytes.get_unchecked(i) };
            if !is_ws(b) {
                self.pos = i;
                return Some(b);
            }
            i += 1;
        }
        self.pos = i;
        None
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    #[cold]
    #[inline(never)]
    pub(super) fn eof_error(&self) -> Error {
        Error::at(ErrorKind::UnexpectedEof, self.bytes, self.bytes.len())
    }

    #[cold]
    #[inline(never)]
    pub(super) fn syntax_error(&self, message: &str) -> Error {
        Error::syntax(message, self.bytes, self.pos)
    }

    #[cold]
    #[inline(never)]
    pub(super) fn trailing_comma_error(&self) -> Error {
        self.syntax_error("trailing comma")
    }

    #[cold]
    #[inline(never)]
    fn value_error(&self, b: u8) -> Error {
        match b {
            b'+' | b'.' => invalid_number(self.bytes, self.pos),
            b'a'..=b'z' | b'A'..=b'Z' => self.syntax_error("unknown literal"),
            _ => self.syntax_error("expected value"),
        }
    }

    #[inline]
    fn check_depth(&self, offset: usize) -> Result<()> {
        if self.depth >= MAX_DEPTH {
            return Err(error_at(ErrorKind::DepthLimitExceeded, self.bytes, offset));
        }
        Ok(())
    }

    /// Parse a string whose opening quote is at `self.pos`, leaving the
    /// cursor just past the closing quote. Clean strings borrow from the
    /// input; strings containing escapes own an unescaped buffer.
    #[inline(always)]
    #[allow(clippy::inline_always)] // keeps the per-string dispatcher free of call/sret overhead
    pub(super) fn parse_string(&mut self) -> Result<Str<'de>> {
        let scanned = scan::scan_string(self.bytes, self.pos)?;
        self.pos = scanned.end;
        Ok(scanned.value)
    }

    /// Validate a string without materializing it (used when skipping
    /// ignored fields).
    fn skip_string(&mut self) -> Result<()> {
        self.pos = scan::scan_string_end(self.bytes, self.pos)?;
        Ok(())
    }

    #[inline]
    fn parse_literal(&mut self) -> Option<Literal> {
        let bytes = self.bytes;
        let start = self.pos;
        // SAFETY: callers only reach here after peeking a literal start byte.
        let rest = unsafe { bytes.get_unchecked(start..) };
        let (len, lit) = match unsafe { *rest.get_unchecked(0) } {
            b't' if rest.starts_with(b"true") => (4, Literal::Bool(true)),
            b'f' if rest.starts_with(b"false") => (5, Literal::Bool(false)),
            b'n' if rest.starts_with(b"null") => (4, Literal::Null),
            _ => return None,
        };
        if !is_token_boundary(bytes, start + len) {
            return None;
        }
        self.pos = start + len;
        Some(lit)
    }

    #[cold]
    #[inline(never)]
    fn unknown_literal(&self) -> Error {
        Error::syntax("unknown literal", self.bytes, self.pos)
    }

    /// Scan and validate a strict JSON number at the cursor, advancing past
    /// it. The cursor must sit at the first byte of the literal (no leading
    /// whitespace).
    #[inline(always)]
    #[allow(clippy::inline_always)] // folds the per-number call into the target dispatch
    fn scan_number(&mut self) -> Result<NumberKind> {
        let start = self.pos;
        let mut end = start;
        let kind = number::scan_kind(self.bytes, start, &mut end)?;
        self.pos = end;
        Ok(kind)
    }

    /// Parse a scalar value whose first byte is already at `self.pos`.
    fn parse_scalar(&mut self) -> Result<Value<'de>> {
        let bytes = self.bytes;
        let Some(b) = self.peek() else {
            return Err(self.eof_error());
        };
        match b {
            b'"' => Ok(Value::Str(self.parse_string()?)),
            b't' | b'f' | b'n' => {
                let Some(lit) = self.parse_literal() else {
                    return Err(self.unknown_literal());
                };
                Ok(match lit {
                    Literal::Null => Value::Null,
                    Literal::Bool(b) => Value::Bool(b),
                })
            },
            b'-' | b'0'..=b'9' => {
                let start = self.pos;
                let scanned = scan_number_at(bytes, &mut self.pos)?;
                match scanned.kind {
                    NumberKind::U64(u) => Ok(Value::U64(u)),
                    NumberKind::I64(i) => Ok(Value::I64(i)),
                    NumberKind::BigInt { .. } | NumberKind::Float { .. } => {
                        Ok(Value::F64(scanned.to_f64(bytes, start)?))
                    },
                }
            },
            _ => Err(self.value_error(b)),
        }
    }

    #[cold]
    #[inline(never)]
    #[allow(clippy::needless_pass_by_value)] // cold handler keeps the caller's by-value visitor ABI
    fn deserialize_option_slow<V>(&mut self, visitor: V) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        match self.peek_non_ws() {
            Some(b'n') => {
                let bytes = self.bytes;
                let pos = self.pos;
                let rest = unsafe { bytes.get_unchecked(pos..) };
                if rest.len() >= 4 && rest.starts_with(b"null") && is_token_boundary(bytes, pos + 4)
                {
                    self.pos = pos + 4;
                    visitor.visit_none()
                } else {
                    visitor.visit_some(self)
                }
            },
            Some(_) | None => visitor.visit_some(self),
        }
    }

    fn parse_scalar_or_type_error<V: Visitor<'de>>(&mut self, visitor: &V) -> Result<Value<'de>> {
        match self.peek_non_ws() {
            Some(b'[') => Err(de::Error::invalid_type(Unexpected::Seq, visitor)),
            Some(b'{') => Err(de::Error::invalid_type(Unexpected::Map, visitor)),
            None => Err(self.eof_error()),
            Some(_) => self.parse_scalar(),
        }
    }

    fn parse_value<V: Visitor<'de>>(&mut self, visitor: V) -> Result<V::Value> {
        let bytes = self.bytes;
        match self.peek_non_ws() {
            Some(b'[') => self.parse_array(visitor),
            Some(b'{') => self.parse_object(visitor),
            Some(b'"') => {
                let s = self.parse_string()?;
                match s {
                    Str::Static(s) => visitor.visit_borrowed_str(s),
                    Str::Dynamic(s) => visitor.visit_string(s),
                }
            },
            Some(b't' | b'f' | b'n') => match self.parse_literal() {
                Some(Literal::Null) => visitor.visit_unit(),
                Some(Literal::Bool(b)) => visitor.visit_bool(b),
                None => Err(self.unknown_literal()),
            },
            Some(b'-' | b'0'..=b'9') => {
                let start = self.pos;
                let number = self.scan_number()?;
                visit_any_number(number, bytes, start, self.pos, visitor)
            },
            Some(b) => Err(self.value_error(b)),
            None => Err(self.eof_error()),
        }
    }

    fn parse_array<V: Visitor<'de>>(&mut self, visitor: V) -> Result<V::Value> {
        let open = self.pos;
        self.check_depth(open)?;
        self.pos += 1;
        self.depth += 1;
        let result = visitor.visit_seq(SeqAccess {
            de: &mut *self,
            first: true,
        });
        self.depth -= 1;
        match result {
            Ok(value) => {
                self.end_seq()?;
                Ok(value)
            },
            Err(err) => Err(err),
        }
    }

    fn parse_object<V: Visitor<'de>>(&mut self, visitor: V) -> Result<V::Value> {
        let open = self.pos;
        self.check_depth(open)?;
        self.pos += 1;
        self.depth += 1;
        let result = visitor.visit_map(MapAccess {
            de: &mut *self,
            first: true,
        });
        self.depth -= 1;
        match result {
            Ok(value) => {
                self.end_map()?;
                Ok(value)
            },
            Err(err) => Err(err),
        }
    }

    #[inline]
    fn end_seq(&mut self) -> Result<()> {
        if self.bytes.get(self.pos) == Some(&b']') {
            self.pos += 1;
            return Ok(());
        }
        self.end_container_error(b']', "expected ']'")
    }

    #[inline]
    fn end_map(&mut self) -> Result<()> {
        if self.bytes.get(self.pos) == Some(&b'}') {
            self.pos += 1;
            return Ok(());
        }
        self.end_container_error(b'}', "expected '}'")
    }

    #[cold]
    #[inline(never)]
    fn end_container_error(&mut self, close: u8, message: &'static str) -> Result<()> {
        match self.peek_non_ws() {
            Some(b) if b == close => {
                self.pos += 1;
                Ok(())
            },
            Some(_) => Err(self.syntax_error(message)),
            None => Err(self.eof_error()),
        }
    }

    pub(super) fn parse_seq<V: Visitor<'de>>(&mut self, visitor: V) -> Result<V::Value> {
        let Some(b) = self.peek_non_ws() else {
            return Err(self.eof_error());
        };
        if b == b'[' {
            return self.parse_array(visitor);
        }
        self.parse_seq_other(b, visitor)
    }

    #[cold]
    #[inline(never)]
    #[allow(clippy::needless_pass_by_value)] // cold handler keeps the caller's by-value visitor ABI
    fn parse_seq_other<V: Visitor<'de>>(&mut self, b: u8, visitor: V) -> Result<V::Value> {
        if b == b'{' {
            return Err(de::Error::invalid_type(Unexpected::Map, &visitor));
        }
        let value = self.parse_scalar()?;
        Err(invalid_type_value(&value, &visitor))
    }

    fn parse_map<V: Visitor<'de>>(&mut self, visitor: V) -> Result<V::Value> {
        let Some(b) = self.peek_non_ws() else {
            return Err(self.eof_error());
        };
        if b == b'{' {
            return self.parse_object(visitor);
        }
        self.parse_map_other(b, visitor)
    }

    #[cold]
    #[inline(never)]
    #[allow(clippy::needless_pass_by_value)] // cold handler keeps the caller's by-value visitor ABI
    fn parse_map_other<V: Visitor<'de>>(&mut self, b: u8, visitor: V) -> Result<V::Value> {
        if b == b'[' {
            return Err(de::Error::invalid_type(Unexpected::Seq, &visitor));
        }
        let value = self.parse_scalar()?;
        Err(invalid_type_value(&value, &visitor))
    }

    pub(super) fn parse_struct<V: Visitor<'de>>(&mut self, visitor: V) -> Result<V::Value> {
        let Some(b) = self.peek_non_ws() else {
            return Err(self.eof_error());
        };
        if b == b'{' {
            return self.parse_object(visitor);
        }
        self.parse_struct_other(b, visitor)
    }

    /// Structs may also be represented as arrays of fields.
    #[cold]
    #[inline(never)]
    fn parse_struct_other<V: Visitor<'de>>(&mut self, b: u8, visitor: V) -> Result<V::Value> {
        if b == b'[' {
            return self.parse_array(visitor);
        }
        let value = self.parse_scalar()?;
        Err(invalid_type_value(&value, &visitor))
    }

    /// Bytes targets accept either a JSON string (borrowed when escape-free,
    /// owned when escaped) or a JSON array of numbers, matching
    /// `serde_json`'s `deserialize_bytes` contract. `serde_bytes` uses these
    /// methods too.
    fn parse_bytes<V: Visitor<'de>>(&mut self, visitor: V) -> Result<V::Value> {
        match self.peek_non_ws() {
            Some(b'"') => {
                let s = self.parse_string()?;
                match s {
                    Str::Static(s) => visitor.visit_borrowed_bytes(s.as_bytes()),
                    Str::Dynamic(s) => visitor.visit_byte_buf(s.into_bytes()),
                }
            },
            Some(b'[') => self.parse_array(visitor),
            Some(b'{') => Err(de::Error::invalid_type(Unexpected::Map, &visitor)),
            None => Err(self.eof_error()),
            Some(_) => {
                let value = self.parse_scalar()?;
                Err(invalid_type_value(&value, &visitor))
            },
        }
    }

    #[allow(clippy::cast_possible_truncation)] // low-word comparisons and boundary byte extraction
    fn parse_bool<V: Visitor<'de>>(&mut self, visitor: V) -> Result<V::Value> {
        let bytes = self.bytes;
        let start = self.pos;
        if start + 8 <= bytes.len() {
            // SAFETY: `start + 8 <= bytes.len()` covers the unaligned load.
            let word =
                u64::from_le(unsafe { bytes.as_ptr().add(start).cast::<u64>().read_unaligned() });
            if word as u32 == TRUE_BYTES {
                if !is_token_byte((word >> 32) as u8) {
                    self.pos = start + 4;
                    return visitor.visit_bool(true);
                }
                return Err(self.unknown_literal());
            }
            if word & 0xff_ffff_ffff == FALSE_BYTES {
                if !is_token_byte((word >> 40) as u8) {
                    self.pos = start + 5;
                    return visitor.visit_bool(false);
                }
                return Err(self.unknown_literal());
            }
            let b = word as u8;
            if b == b't' || b == b'f' {
                return Err(self.unknown_literal());
            }
            if b > b' ' {
                return self.parse_bool_other(b, visitor);
            }
        } else {
            return self.parse_bool_tail(visitor);
        }
        self.parse_bool_slow(visitor)
    }

    /// Literal parsing for the last seven input bytes, where the fast word
    /// load in [`Self::parse_bool`] does not fit.
    #[cold]
    #[inline(never)]
    #[allow(clippy::needless_pass_by_value)] // cold handler keeps the caller's by-value visitor ABI
    fn parse_bool_tail<V: Visitor<'de>>(&mut self, visitor: V) -> Result<V::Value> {
        let bytes = self.bytes;
        let start = self.pos;
        let rest = unsafe { bytes.get_unchecked(start..) };
        if let Some(&b) = rest.first() {
            if b == b'f' {
                if rest.len() >= 5
                    && rest.starts_with(b"false")
                    && (rest.len() == 5 || !is_token_byte(rest[5]))
                {
                    self.pos = start + 5;
                    return visitor.visit_bool(false);
                }
                return Err(self.unknown_literal());
            }
            if b == b't' {
                if rest.len() >= 4
                    && rest.starts_with(b"true")
                    && (rest.len() == 4 || !is_token_byte(rest[4]))
                {
                    self.pos = start + 4;
                    return visitor.visit_bool(true);
                }
                return Err(self.unknown_literal());
            }
            if b > b' ' {
                return self.parse_bool_other(b, visitor);
            }
        }
        self.parse_bool_slow(visitor)
    }

    #[cold]
    #[inline(never)]
    fn parse_bool_slow<V: Visitor<'de>>(&mut self, visitor: V) -> Result<V::Value> {
        let Some(b) = self.peek_non_ws() else {
            return Err(self.eof_error());
        };
        if b == b't' || b == b'f' {
            return self.parse_bool(visitor);
        }
        self.parse_bool_other(b, visitor)
    }

    #[cold]
    #[inline(never)]
    #[allow(clippy::needless_pass_by_value)] // cold handler keeps the caller's by-value visitor ABI
    fn parse_bool_other<V: Visitor<'de>>(&mut self, b: u8, visitor: V) -> Result<V::Value> {
        let bytes = self.bytes;
        let start = self.pos;
        match b {
            b'n' => {
                let rest = unsafe { bytes.get_unchecked(start..) };
                if rest.len() >= 4
                    && rest.starts_with(b"null")
                    && is_token_boundary(bytes, start + 4)
                {
                    self.pos = start + 4;
                    Err(de::Error::invalid_type(Unexpected::Unit, &visitor))
                } else {
                    Err(self.unknown_literal())
                }
            },
            b'[' => Err(de::Error::invalid_type(Unexpected::Seq, &visitor)),
            b'{' => Err(de::Error::invalid_type(Unexpected::Map, &visitor)),
            _ => {
                let value = self.parse_scalar()?;
                Err(invalid_type_value(&value, &visitor))
            },
        }
    }

    fn parse_unit<V: Visitor<'de>>(&mut self, visitor: V) -> Result<V::Value> {
        match self.parse_scalar_or_type_error(&visitor)? {
            Value::Null => visitor.visit_unit(),
            other => Err(invalid_type_value(&other, &visitor)),
        }
    }

    fn parse_str<V: Visitor<'de>>(&mut self, visitor: V) -> Result<V::Value> {
        let bytes = self.bytes;
        let start = self.pos;
        if start < bytes.len() && unsafe { *bytes.get_unchecked(start) } == b'"' {
            let s = self.parse_string()?;
            return match s {
                Str::Static(s) => visitor.visit_borrowed_str(s),
                Str::Dynamic(s) => visitor.visit_string(s),
            };
        }
        self.parse_str_slow(visitor)
    }

    #[cold]
    #[inline(never)]
    #[allow(clippy::needless_pass_by_value)]
    fn parse_str_slow<V: Visitor<'de>>(&mut self, visitor: V) -> Result<V::Value> {
        let Some(b) = self.peek_non_ws() else {
            return Err(self.eof_error());
        };
        if b == b'"' {
            return self.parse_str(visitor);
        }
        self.parse_str_other(b, visitor)
    }

    #[cold]
    #[inline(never)]
    #[allow(clippy::needless_pass_by_value)] // cold handler keeps the caller's by-value visitor ABI
    fn parse_str_other<V: Visitor<'de>>(&mut self, b: u8, visitor: V) -> Result<V::Value> {
        match b {
            b'[' => Err(de::Error::invalid_type(Unexpected::Seq, &visitor)),
            b'{' => Err(de::Error::invalid_type(Unexpected::Map, &visitor)),
            _ => {
                let value = self.parse_scalar()?;
                Err(invalid_type_value(&value, &visitor))
            },
        }
    }

    fn parse_char<V: Visitor<'de>>(&mut self, visitor: V) -> Result<V::Value> {
        match self.parse_scalar_or_type_error(&visitor)? {
            Value::Str(s) => {
                let mut chars = s.as_str().chars();
                match (chars.next(), chars.next()) {
                    (Some(c), None) => visitor.visit_char(c),
                    _ => Err(de::Error::invalid_value(
                        Unexpected::Str(s.as_str()),
                        &"a single character",
                    )),
                }
            },
            other => Err(invalid_type_value(&other, &visitor)),
        }
    }

    fn parse_integer<V: Visitor<'de>>(&mut self, visitor: V) -> Result<V::Value> {
        let bytes = self.bytes;
        let start = self.pos;
        if start < bytes.len() {
            // SAFETY: `start < bytes.len()`.
            let b = unsafe { *bytes.get_unchecked(start) };
            if b.wrapping_sub(b'0') <= 9 || is_number_start(b) {
                let number = self.scan_number()?;
                return visit_integer_target(number, self.bytes, start, self.pos, visitor);
            }
            if b > b' ' {
                return self.parse_non_number_other(b, visitor);
            }
        }
        self.parse_integer_slow(visitor)
    }

    #[cold]
    #[inline(never)]
    #[allow(clippy::needless_pass_by_value)]
    fn parse_integer_slow<V: Visitor<'de>>(&mut self, visitor: V) -> Result<V::Value> {
        let Some(b) = self.peek_non_ws() else {
            return Err(self.eof_error());
        };
        if is_number_start(b) {
            return self.parse_integer(visitor);
        }
        self.parse_non_number_other(b, visitor)
    }

    fn parse_f64<V: Visitor<'de>>(&mut self, visitor: V) -> Result<V::Value> {
        let bytes = self.bytes;
        let start = self.pos;
        if start < bytes.len() {
            // SAFETY: `start < bytes.len()`.
            let b = unsafe { *bytes.get_unchecked(start) };
            if b.wrapping_sub(b'0') <= 9 || is_number_start(b) {
                let (num, end) = number::parse_prefix(bytes, start)?;
                self.pos = end;
                return match num {
                    Num::U64(u) => visitor.visit_u64(u),
                    Num::I64(i) => visitor.visit_i64(i),
                    Num::F64(f) => visitor.visit_f64(f),
                };
            }
            if b > b' ' {
                return self.parse_non_number_other(b, visitor);
            }
        }
        self.parse_f64_slow(visitor)
    }

    #[cold]
    #[inline(never)]
    #[allow(clippy::needless_pass_by_value)]
    fn parse_f64_slow<V: Visitor<'de>>(&mut self, visitor: V) -> Result<V::Value> {
        let Some(b) = self.peek_non_ws() else {
            return Err(self.eof_error());
        };
        if is_number_start(b) {
            return self.parse_f64(visitor);
        }
        self.parse_non_number_other(b, visitor)
    }

    #[cold]
    #[inline(never)]
    #[allow(clippy::needless_pass_by_value)]
    fn parse_non_number_other<V: Visitor<'de>>(&mut self, b: u8, visitor: V) -> Result<V::Value> {
        match b {
            b'+' | b'.' => Err(invalid_number(self.bytes, self.pos)),
            b'[' => Err(de::Error::invalid_type(Unexpected::Seq, &visitor)),
            b'{' => Err(de::Error::invalid_type(Unexpected::Map, &visitor)),
            _ => {
                let value = self.parse_scalar()?;
                visit_scalar_number_target(value, visitor)
            },
        }
    }

    fn parse_f32<V: Visitor<'de>>(&mut self, visitor: V) -> Result<V::Value> {
        if let Some(b) = self.peek_non_ws()
            && is_number_start(b)
        {
            let start = self.pos;
            let number = self.scan_number()?;
            return visit_f32_target(number, self.bytes, start, self.pos, visitor);
        }
        self.parse_f64(visitor)
    }

    fn parse_enum<V: Visitor<'de>>(
        &mut self,
        _name: &'static str,
        _variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value> {
        match self.peek_non_ws() {
            Some(b'{') => {
                let open = self.pos;
                self.check_depth(open)?;
                self.pos += 1;
                self.depth += 1;
                let result = visitor.visit_enum(EnumMapAccess { de: &mut *self });
                self.depth -= 1;
                match result {
                    Ok(value) => {
                        self.end_map()?;
                        Ok(value)
                    },
                    Err(err) => Err(err),
                }
            },
            Some(b'"') => visitor.visit_enum(UnitVariantAccess { de: &mut *self }),
            Some(b'[') => Err(de::Error::invalid_type(Unexpected::Seq, &visitor)),
            None => Err(self.eof_error()),
            Some(_) => {
                let value = self.parse_scalar()?;
                Err(invalid_type_value(&value, &visitor))
            },
        }
    }

    fn skip_value(&mut self) -> Result<()> {
        self.skip_ws();
        let bytes = self.bytes;
        match self.peek() {
            Some(b'[') => self.skip_array(),
            Some(b'{') => self.skip_object(),
            Some(b'"') => self.skip_string(),
            Some(b'-' | b'0'..=b'9') => {
                scan_number_at(bytes, &mut self.pos)?;
                Ok(())
            },
            Some(b't' | b'f' | b'n') => {
                if self.parse_literal().is_none() {
                    return Err(self.unknown_literal());
                }
                Ok(())
            },
            Some(b) => Err(self.value_error(b)),
            None => Err(Error::at(ErrorKind::UnexpectedEof, bytes, bytes.len())),
        }
    }

    fn skip_array(&mut self) -> Result<()> {
        let open = self.pos;
        self.check_depth(open)?;
        self.pos += 1;
        self.depth += 1;
        let result = self.skip_seq_contents();
        self.depth -= 1;
        result
    }

    fn skip_object(&mut self) -> Result<()> {
        let open = self.pos;
        self.check_depth(open)?;
        self.pos += 1;
        self.depth += 1;
        let result = self.skip_object_contents();
        self.depth -= 1;
        result
    }

    fn skip_seq_contents(&mut self) -> Result<()> {
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(());
        }
        loop {
            self.skip_value()?;
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                    self.skip_ws();
                    match self.peek() {
                        Some(b']') => return Err(self.trailing_comma_error()),
                        Some(_) => {},
                        None => return Err(self.eof_error()),
                    }
                },
                Some(b']') => {
                    self.pos += 1;
                    return Ok(());
                },
                Some(_) => return Err(self.syntax_error("expected ',' or ']'")),
                None => return Err(self.eof_error()),
            }
        }
    }

    fn skip_object_contents(&mut self) -> Result<()> {
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(());
        }
        loop {
            self.skip_ws();
            match self.peek() {
                Some(b'"') => self.skip_string()?,
                Some(_) => return Err(self.syntax_error("key must be a string")),
                None => return Err(self.eof_error()),
            }
            self.skip_ws();
            match self.peek() {
                Some(b':') => self.pos += 1,
                Some(_) => return Err(self.syntax_error("expected ':'")),
                None => return Err(self.eof_error()),
            }
            self.skip_value()?;
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                    self.skip_ws();
                    match self.peek() {
                        Some(b'}') => return Err(self.trailing_comma_error()),
                        Some(_) => {},
                        None => return Err(self.eof_error()),
                    }
                },
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(());
                },
                Some(_) => return Err(self.syntax_error("expected ',' or '}'")),
                None => return Err(self.eof_error()),
            }
        }
    }
}

impl<'de> serde::Deserializer<'de> for &mut Deserializer<'de> {
    type Error = Error;

    fn deserialize_any<V>(self, visitor: V) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        self.parse_value(visitor)
    }

    fn deserialize_bool<V>(self, visitor: V) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        self.parse_bool(visitor)
    }

    fn deserialize_i8<V>(self, visitor: V) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        self.parse_integer(visitor)
    }

    fn deserialize_i16<V>(self, visitor: V) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        self.parse_integer(visitor)
    }

    fn deserialize_i32<V>(self, visitor: V) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        self.parse_integer(visitor)
    }

    fn deserialize_i64<V>(self, visitor: V) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        self.parse_integer(visitor)
    }

    fn deserialize_i128<V>(self, visitor: V) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        self.parse_integer(visitor)
    }

    fn deserialize_u8<V>(self, visitor: V) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        self.parse_integer(visitor)
    }

    fn deserialize_u16<V>(self, visitor: V) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        self.parse_integer(visitor)
    }

    fn deserialize_u32<V>(self, visitor: V) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        self.parse_integer(visitor)
    }

    fn deserialize_u64<V>(self, visitor: V) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        self.parse_integer(visitor)
    }

    fn deserialize_u128<V>(self, visitor: V) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        self.parse_integer(visitor)
    }

    fn deserialize_f32<V>(self, visitor: V) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        self.parse_f32(visitor)
    }

    fn deserialize_f64<V>(self, visitor: V) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        self.parse_f64(visitor)
    }

    fn deserialize_char<V>(self, visitor: V) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        self.parse_char(visitor)
    }

    fn deserialize_str<V>(self, visitor: V) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        self.parse_str(visitor)
    }

    fn deserialize_string<V>(self, visitor: V) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        self.parse_str(visitor)
    }

    fn deserialize_bytes<V>(self, visitor: V) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        self.parse_bytes(visitor)
    }

    fn deserialize_byte_buf<V>(self, visitor: V) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        self.parse_bytes(visitor)
    }

    fn deserialize_option<V>(self, visitor: V) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        let bytes = self.bytes;
        let pos = self.pos;
        if pos < bytes.len() {
            // SAFETY: `pos < bytes.len()`.
            let b = unsafe { *bytes.get_unchecked(pos) };
            if b == b'n' {
                let rest = unsafe { bytes.get_unchecked(pos..) };
                if rest.len() >= 4 && rest.starts_with(b"null") && is_token_boundary(bytes, pos + 4)
                {
                    self.pos = pos + 4;
                    return visitor.visit_none();
                }
                return visitor.visit_some(self);
            }
            if b > b' ' {
                return visitor.visit_some(self);
            }
        }
        self.deserialize_option_slow(visitor)
    }

    fn deserialize_unit<V>(self, visitor: V) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        self.parse_unit(visitor)
    }

    fn deserialize_unit_struct<V>(self, _name: &'static str, visitor: V) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        self.parse_unit(visitor)
    }

    fn deserialize_newtype_struct<V>(self, _name: &'static str, visitor: V) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        visitor.visit_newtype_struct(self)
    }

    fn deserialize_seq<V>(self, visitor: V) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        self.parse_seq(visitor)
    }

    fn deserialize_tuple<V>(self, _len: usize, visitor: V) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        self.parse_seq(visitor)
    }

    fn deserialize_tuple_struct<V>(
        self,
        _name: &'static str,
        _len: usize,
        visitor: V,
    ) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        self.parse_seq(visitor)
    }

    fn deserialize_map<V>(self, visitor: V) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        self.parse_map(visitor)
    }

    fn deserialize_struct<V>(
        self,
        _name: &'static str,
        _fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        self.parse_struct(visitor)
    }

    fn deserialize_enum<V>(
        self,
        name: &'static str,
        variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        self.parse_enum(name, variants, visitor)
    }

    fn deserialize_identifier<V>(self, visitor: V) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        self.parse_str(visitor)
    }

    fn deserialize_ignored_any<V>(self, visitor: V) -> Result<V::Value>
    where
        V: Visitor<'de>,
    {
        self.skip_value()?;
        visitor.visit_unit()
    }
}
