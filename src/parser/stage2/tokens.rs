//! Bare-token parsing and index-entry predicates for stage 2.

use super::state::syntax;
use crate::{
    Result,
    parser::{
        number,
        stage1::{CLASSES, class, is_token_byte},
    },
    value::Value,
};

/// Parse the bare-token value starting at `off` in value position.
#[inline(always)]
#[allow(clippy::inline_always)] // removes the per-value call from the hot walk
pub(crate) fn parse_token_at(bytes: &[u8], off: usize) -> Result<Value<'static>> {
    parse_token_at_byte(bytes, off, bytes[off])
}

/// Parse the bare token whose first byte `b` is already loaded.
#[inline(always)]
#[allow(clippy::inline_always)] // removes the per-value call from the hot walk
pub(crate) fn parse_token_at_byte(bytes: &[u8], off: usize, b: u8) -> Result<Value<'static>> {
    if b.wrapping_sub(b'0') <= 9 {
        return number::parse_at(bytes, off);
    }
    match b {
        b'-' | b'+' | b'.' => return number::parse_at(bytes, off),
        b't' => {
            if complete_token_at(bytes, off, b"true") {
                return Ok(Value::Bool(true));
            }
        },
        b'f' => {
            if complete_token_at(bytes, off, b"false") {
                return Ok(Value::Bool(false));
            }
        },
        b'n' => {
            if complete_token_at(bytes, off, b"null") {
                return Ok(Value::Null);
            }
        },
        _ => {},
    }
    Err(syntax("unknown literal", bytes, off))
}

/// Whether the exact `literal` starts at `off` and is not continued by a
/// token byte.
#[inline(always)]
#[allow(clippy::inline_always)] // folds literal checks into the token dispatch
fn complete_token_at(bytes: &[u8], off: usize, literal: &[u8]) -> bool {
    let Some(rest) = bytes.get(off..) else {
        return false;
    };
    if rest.len() < literal.len() || &rest[..literal.len()] != literal {
        return false;
    }
    rest.len() == literal.len() || !is_token_byte(rest[literal.len()])
}

/// Whether the next index entry at `idx` is a comma.
#[inline]
pub(super) fn comma_follows(bytes: &[u8], index: &[u32], idx: usize) -> bool {
    index
        .get(idx)
        .is_some_and(|&next| unsafe { *bytes.get_unchecked(next as usize) } == b',')
}

/// Whether an index entry starts a scalar value: a quote or a bare token.
#[inline(always)]
#[allow(clippy::inline_always)] // folds the byte-class check into the scalar loop
pub(super) fn is_scalar_entry(b: u8) -> bool {
    CLASSES[usize::from(b)] & (class::TOKEN | class::QUOTE) != 0
}

/// Whether an index entry starts a bare-token value (number, boolean, or
/// null). Flat scalar runs handle only these; arrays holding strings use the
/// generic walk so string parsing stays free of the run's frame state.
#[inline(always)]
#[allow(clippy::inline_always)] // folds the byte-class check into the run loop
pub(crate) fn is_token_entry(b: u8) -> bool {
    CLASSES[usize::from(b)] & class::TOKEN != 0
}
