//! Error construction and trailing-input classification.

use serde::de::{self, Unexpected, Visitor};

use crate::{
    Error, ErrorKind, Value,
    parser::stage1::{is_token_byte, skip_string},
};

/// Build a located error out of line so hot paths keep only a cold call.
#[cold]
#[inline(never)]
pub(super) fn error_at(kind: ErrorKind, bytes: &[u8], offset: usize) -> Error {
    Error::at(kind, bytes, offset)
}

#[cold]
#[inline(never)]
pub(super) fn invalid_number(bytes: &[u8], start: usize) -> Error {
    Error::at(ErrorKind::InvalidNumber, bytes, start)
}

/// Classify trailing bytes after a complete root like the DOM parser: a byte
/// outside the stage-1 structural, token, whitespace, and string alphabets
/// anywhere in the suffix reports `Syntax("unexpected character")` at that
/// byte, while an otherwise stage-1-valid suffix reports `TrailingCharacters`
/// at `start`. An unterminated trailing string reports `TrailingCharacters`
/// at `start`.
#[cold]
#[inline(never)]
pub(super) fn trailing_error(bytes: &[u8], start: usize) -> Error {
    let mut i = start;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'"' {
            match skip_string(bytes, i) {
                Ok((end, _)) => i = end,
                Err(_) => return Error::at(ErrorKind::TrailingCharacters, bytes, start),
            }
        } else if is_ws(b)
            || is_token_byte(b)
            || matches!(b, b'{' | b'}' | b'[' | b']' | b',' | b':')
        {
            i += 1;
        } else {
            return Error::syntax("unexpected character", bytes, i);
        }
    }
    Error::at(ErrorKind::TrailingCharacters, bytes, start)
}

pub(super) fn is_ws(b: u8) -> bool {
    matches!(b, b' ' | b'\n' | b'\r' | b'\t')
}

/// Whether a bare token at `at` ends: end of input or a byte outside the token
/// character set. Placement of the following byte is checked by the caller.
pub(super) fn is_token_boundary(bytes: &[u8], at: usize) -> bool {
    bytes.get(at).is_none_or(|&b| !is_token_byte(b))
}

fn value_unexpected<'a>(value: &'a Value<'_>) -> Unexpected<'a> {
    match value {
        Value::Null => Unexpected::Unit,
        Value::Bool(b) => Unexpected::Bool(*b),
        Value::U64(u) => Unexpected::Unsigned(*u),
        Value::I64(i) => Unexpected::Signed(*i),
        Value::F64(f) => Unexpected::Float(*f),
        Value::Str(s) => Unexpected::Str(s.as_str()),
        Value::Array(_) => Unexpected::Seq,
        Value::Object(_) => Unexpected::Map,
    }
}

/// Reject a payload variant when the wire form only carries a unit variant.
pub(super) fn unit_variant_error(expected: &'static str) -> Error {
    de::Error::invalid_type(Unexpected::UnitVariant, &expected)
}

pub(super) fn invalid_type_value<'a, 'de, V: Visitor<'de>>(
    value: &'a Value<'_>,
    visitor: &V,
) -> Error {
    de::Error::invalid_type(value_unexpected(value), visitor)
}
