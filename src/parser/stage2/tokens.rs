//! Bare-token parsing and index-entry predicates for stage 2.

use super::state::syntax;
use crate::{Result, parser::number, value::Value};

/// Stage-2 byte action bits. Index entry bytes are stage 1's token, quote, or
/// structural classes; token bytes also carry the number or literal kind so
/// the object member loop and bare-token parser share one table lookup.
pub(super) mod action {
    /// Token byte that starts a number (`0`..=`9`, `-`, `+`, `.`).
    pub const NUMBER: u8 = 0x01;
    /// `null`.
    pub const NULL: u8 = 0x02;
    /// `false`.
    pub const FALSE: u8 = 0x04;
    /// `true`.
    pub const TRUE: u8 = 0x08;
    /// Token byte that starts no valid JSON value.
    pub const OTHER_TOKEN: u8 = 0x10;
    /// Mask of every token byte.
    pub const TOKEN_MASK: u8 = 0x1f;
    /// Double quote.
    pub const QUOTE: u8 = 0x20;
    /// Opening bracket of an array.
    pub const ARRAY_OPEN: u8 = 0x40;
    /// Opening brace of an object.
    pub const OBJECT_OPEN: u8 = 0x80;
}

/// Stage-2 action table over all 256 bytes. A private copy keeps the indexed
/// lookup in stage 2 codegen without the imported stage 1 table's GOT load.
static ACTIONS: [u8; 256] = build_actions();

#[allow(clippy::cast_possible_truncation)] // b is the loop index, 0..=255
const fn build_actions() -> [u8; 256] {
    let mut table = [0_u8; 256];
    let mut b = 0_usize;
    while b < 256 {
        let c = b as u8;
        table[b] = match c {
            b'0'..=b'9' | b'-' | b'+' | b'.' => action::NUMBER,
            b'n' => action::NULL,
            b'f' => action::FALSE,
            b't' => action::TRUE,
            b'"' => action::QUOTE,
            b'[' => action::ARRAY_OPEN,
            b'{' => action::OBJECT_OPEN,
            b']' | b'}' | b',' | b':' => 0,
            0x21..=0x7e => action::OTHER_TOKEN,
            _ => 0,
        };
        b += 1;
    }
    table
}

/// Stage-2 action bits for an index entry byte; see [`action`].
#[inline(always)]
#[allow(clippy::inline_always)] // folds the action-table load into the stage-2 dispatch loop
pub(super) fn byte_actions(b: u8) -> u8 {
    ACTIONS[usize::from(b)]
}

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
    parse_token_classed_at_byte(bytes, off, byte_actions(b))
}

/// Parse the bare token whose action bits `actions` are already loaded.
#[inline(always)]
#[allow(clippy::inline_always)] // folds literal checks into the token dispatch
pub(super) fn parse_token_classed_at_byte(
    bytes: &[u8],
    off: usize,
    actions: u8,
) -> Result<Value<'static>> {
    if actions & action::NUMBER != 0 {
        return number::parse_at(bytes, off);
    }
    if actions & action::NULL != 0 {
        if complete_literal_4(bytes, off, b"null") {
            return Ok(Value::Null);
        }
    } else if actions & action::FALSE != 0 {
        if complete_literal_5(bytes, off, b"false") {
            return Ok(Value::Bool(false));
        }
    } else if actions & action::TRUE != 0 && complete_literal_4(bytes, off, b"true") {
        return Ok(Value::Bool(true));
    }
    Err(syntax("unknown literal", bytes, off))
}

/// Whether the exact four-byte `literal` starts at `off` and is not
/// continued by a token byte.
#[inline(always)]
#[allow(clippy::inline_always)] // folds length and boundary checks into the literal dispatch
fn complete_literal_4(bytes: &[u8], off: usize, literal: &[u8; 4]) -> bool {
    let remaining = bytes.len() - off;
    if remaining < 4 {
        return false;
    }
    // SAFETY: `remaining >= 4` covers the unaligned read inside the input.
    let word = u32::from_le(unsafe { bytes.as_ptr().add(off).cast::<u32>().read_unaligned() });
    if word != u32::from_le_bytes(*literal) {
        return false;
    }
    remaining == 4 || !is_token_byte(unsafe { *bytes.get_unchecked(off + 4) })
}

/// Whether the exact five-byte `literal` starts at `off` and is not continued
/// by a token byte.
#[inline(always)]
#[allow(clippy::inline_always)] // folds length and boundary checks into the literal dispatch
fn complete_literal_5(bytes: &[u8], off: usize, literal: &[u8; 5]) -> bool {
    let remaining = bytes.len() - off;
    if remaining < 5 {
        return false;
    }
    // SAFETY: `remaining >= 5` covers both reads inside the input.
    let head = u32::from_le(unsafe { bytes.as_ptr().add(off).cast::<u32>().read_unaligned() });
    let tail = unsafe { *bytes.get_unchecked(off + 4) };
    if head != u32::from_le_bytes([literal[0], literal[1], literal[2], literal[3]])
        || tail != literal[4]
    {
        return false;
    }
    remaining == 5 || !is_token_byte(unsafe { *bytes.get_unchecked(off + 5) })
}

/// Whether `b` continues a bare token run.
#[inline(always)]
#[allow(clippy::inline_always)] // folds the table test into literal boundary checks
fn is_token_byte(b: u8) -> bool {
    byte_actions(b) & action::TOKEN_MASK != 0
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
    byte_actions(b) & (action::TOKEN_MASK | action::QUOTE) != 0
}

/// Whether an index entry starts a bare-token value (number, boolean, or
/// null). Flat scalar runs handle only these; arrays holding strings use the
/// generic walk so string parsing stays free of the run's frame state.
#[inline(always)]
#[allow(clippy::inline_always)] // folds the byte-class check into the run loop
pub(crate) fn is_token_entry(b: u8) -> bool {
    byte_actions(b) & action::TOKEN_MASK != 0
}
