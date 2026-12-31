//! Array element parsing, flat scalar runs, and vector growth.

use super::{
    state::{ArrState, INITIAL_ARRAY_CAPACITY},
    tokens::{comma_follows, is_token_entry, parse_token_at_byte},
};
use crate::{Result, parser::number, value::Value};

/// Maximum element count for the flat scalar-array fast path. Longer arrays
/// use the generic container frame, which scans each element once.
const FLAT_ARRAY_MAX_ELEMENTS: usize = 8;

/// Parse `b` as a strict JSON number when it starts one, keeping the
/// first-byte classification visible to the inlined number scan. Non-number
/// bytes return `None`; pair runs fall back to the counted flat-array scan
/// and leaf elements fall back to [`parse_token_at_byte`].
#[inline(always)]
#[allow(clippy::inline_always)] // shares the byte classification with the number scan
fn parse_number_token(bytes: &[u8], off: usize, b: u8) -> Option<Result<Value<'static>>> {
    if b == b'-' {
        return Some(number::parse_at(bytes, off));
    }
    if b.wrapping_sub(b'0') <= 9 {
        return Some(number::parse_at(bytes, off));
    }
    match b {
        b'+' | b'.' => Some(number::parse_at(bytes, off)),
        _ => None,
    }
}

/// Pre-scan a complete flat scalar array whose opening `[` is consumed and
/// whose first element entry is at `start`. Returns the index entry just
/// past the closing `]` and the element count, or `None` when the entries
/// are not a short flat scalar array. Performs no span or index mutation.
#[inline(always)]
#[allow(clippy::inline_always)] // folded into the flat-array run loop
fn scan_flat_scalar_array(bytes: &[u8], index: &[u32], start: usize) -> Option<(usize, usize)> {
    let len = index.len();
    let mut p = start;
    let mut count = 0_usize;
    loop {
        // Each element consumes an entry pair: the scalar and the following
        // comma or closing bracket.
        if len - p < 2 {
            return None;
        }
        // SAFETY: `p + 1 < index.len()`; stage 1 emits offsets inside `bytes`.
        let entry = unsafe { *index.get_unchecked(p) };
        if !is_token_entry(unsafe { *bytes.get_unchecked(entry as usize) }) {
            return None;
        }
        let next = unsafe { *index.get_unchecked(p + 1) };
        let nb = unsafe { *bytes.get_unchecked(next as usize) };
        count += 1;
        if nb == b']' {
            return Some((p + 2, count));
        }
        if nb != b',' || count >= FLAT_ARRAY_MAX_ELEMENTS {
            return None;
        }
        p += 2;
    }
}

/// Parse the `count` bare-token elements of a pre-scanned flat scalar array
/// starting at element entry `start`, stepping over each element's comma.
/// The pre-scan verified the entry layout and closing bracket, so the vector
/// is sized once with no growth check per element.
#[inline(always)]
#[allow(clippy::inline_always)] // keeps the flat-array element loop with its caller
fn parse_flat_scalar_leaf<'a>(
    bytes: &'a [u8],
    index: &[u32],
    start: usize,
    count: usize,
) -> Result<Vec<Value<'a>>> {
    let mut leaf: Vec<Value<'a>> = Vec::with_capacity(count);
    let ptr = leaf.as_mut_ptr();
    let mut q = start;
    for written in 0..count {
        // SAFETY: stage 1 emits offsets inside `bytes`.
        let off = unsafe { *index.get_unchecked(q) } as usize;
        let b = unsafe { *bytes.get_unchecked(off) };
        let v = match parse_number_token(bytes, off, b) {
            Some(number) => number?,
            None => parse_token_at_byte(bytes, off, b)?,
        };
        // SAFETY: the pre-scan counted `count` elements and the vector has
        // capacity `count`; the slot at `written` is uninitialized, and
        // publishing the new length moves `v` into the vector. An error in a
        // later element drops the prefix through the length.
        unsafe {
            ptr.add(written).write(v);
            leaf.set_len(written + 1);
        }
        q += 2;
    }
    Ok(leaf)
}

/// Publish the length of an array frame vector after a pair run writes its
/// slots. All slots below `len` are initialized.
#[inline(always)]
#[allow(clippy::inline_always)] // folds the length update into the pair run
fn set_items_len(items: &mut Vec<Value<'_>>, len: usize) {
    // SAFETY: existing elements below the run's starting length and the slots
    // written by the caller cover `0..len`.
    unsafe { items.set_len(len) };
}

/// Parse a run of sibling flat scalar arrays as elements of the open array
/// frame `items`/`state`. The caller has consumed the opening `[` of the
/// first array and verified that its first element entry at `*idx` starts a
/// bare token. On success returns `true` after appending every parsed array
/// and advancing `*idx` and `*state` as the generic walk would; returns
/// `false` without mutating anything when the first array is not flat. A
/// later sibling that is not flat stops the run unconsumed and leaves the
/// generic walk to handle it.
#[inline(never)]
pub(super) fn try_parse_flat_scalar_run<'a>(
    items: &mut Vec<Value<'a>>,
    state: &mut ArrState,
    idx: &mut usize,
    bytes: &'a [u8],
    index: &[u32],
) -> Result<bool> {
    let mut progressed = false;
    let len = index.len();
    let mut cur = *idx;
    let mut start = cur;
    let mut arr_state = *state;
    loop {
        // Two-element numeric arrays (coordinate pairs) skip the counted
        // scan/parse split and consume the parent separator directly. The
        // pair loop owns the parent vector cursor while it appends, and a
        // shared six-entry bound covers both the pair and its separator plus
        // the next sibling's opening bracket. Non-number pairs, malformed
        // layouts, and the final entries fall through to the counted scan.
        if start + 6 <= len {
            let mut items_len = items.len();
            let mut items_cap = items.capacity();
            let mut items_ptr = items.as_mut_ptr();
            while start + 6 <= len {
                // SAFETY: `start + 5 < len`; stage 1 emits offsets inside
                // `bytes`.
                let (first_off, second_off, first_b, second_b, comma_b, close_b) = unsafe {
                    let first_off = *index.get_unchecked(start) as usize;
                    let second_off = *index.get_unchecked(start + 2) as usize;
                    (
                        first_off,
                        second_off,
                        *bytes.get_unchecked(first_off),
                        *bytes.get_unchecked(second_off),
                        *bytes.get_unchecked(*index.get_unchecked(start + 1) as usize),
                        *bytes.get_unchecked(*index.get_unchecked(start + 3) as usize),
                    )
                };
                if comma_b != b',' || close_b != b']' {
                    break;
                }
                let first = match parse_number_token(bytes, first_off, first_b) {
                    Some(Ok(value)) => value,
                    Some(Err(error)) => {
                        set_items_len(items, items_len);
                        return Err(error);
                    },
                    None => break,
                };
                let second = match parse_number_token(bytes, second_off, second_b) {
                    Some(Ok(value)) => value,
                    Some(Err(error)) => {
                        set_items_len(items, items_len);
                        return Err(error);
                    },
                    None => break,
                };
                if items_len == items_cap {
                    set_items_len(items, items_len);
                    grow_array_items(items, items_len);
                    items_cap = items.capacity();
                    items_ptr = items.as_mut_ptr();
                }
                let mut leaf: Vec<Value<'a>> = Vec::with_capacity(2);
                let ptr = leaf.as_mut_ptr();
                // SAFETY: `leaf` has capacity 2 and both slots are
                // uninitialized; `items_ptr` has room for `items_len`
                // elements after the growth check. Publishing both lengths
                // moves the values in.
                unsafe {
                    ptr.write(first);
                    ptr.add(1).write(second);
                    leaf.set_len(2);
                    items_ptr.add(items_len).write(Value::Array(leaf));
                }
                items_len += 1;
                // SAFETY: `start + 5 < len`; stage 1 emits offsets inside
                // `bytes`.
                let (delim, next) = unsafe {
                    (
                        *index.get_unchecked(start + 4),
                        *index.get_unchecked(start + 5),
                    )
                };
                if unsafe { *bytes.get_unchecked(delim as usize) } == b',' {
                    if unsafe { *bytes.get_unchecked(next as usize) } == b'[' {
                        start += 6;
                        continue;
                    }
                    set_items_len(items, items_len);
                    *idx = start + 5;
                    *state = ArrState::Value;
                    return Ok(true);
                }
                set_items_len(items, items_len);
                *idx = start + 4;
                *state = ArrState::CommaOrClose;
                return Ok(true);
            }
            if items_len != items.len() {
                set_items_len(items, items_len);
            }
            if start != *idx {
                progressed = true;
                cur = start - 1;
                arr_state = ArrState::Value;
            }
        }
        let Some((end, count)) = scan_flat_scalar_array(bytes, index, start) else {
            break;
        };
        let leaf = parse_flat_scalar_leaf(bytes, index, start, count)?;
        cur = end;
        array_push_after(
            items,
            &mut arr_state,
            Value::Array(leaf),
            bytes,
            index,
            &mut cur,
        );
        progressed = true;
        if arr_state != ArrState::Value {
            break;
        }
        let Some(&open) = index.get(cur) else {
            break;
        };
        // SAFETY: stage 1 emits offsets inside `bytes`.
        if unsafe { *bytes.get_unchecked(open as usize) } != b'[' {
            break;
        }
        start = cur + 1;
    }
    *idx = cur;
    *state = arr_state;
    Ok(progressed)
}

/// Append one value to an array frame and consume a following comma, moving
/// the frame to the next value state or the comma/close state.
#[inline(always)]
#[allow(clippy::inline_always)] // removes the per-value call from the array loop
pub(super) fn array_push_after<'a>(
    items: &mut Vec<Value<'a>>,
    state: &mut ArrState,
    value: Value<'a>,
    bytes: &[u8],
    index: &[u32],
    idx: &mut usize,
) {
    push_array_item(items, value);
    if comma_follows(bytes, index, *idx) {
        *idx += 1;
        *state = ArrState::Value;
    } else {
        *state = ArrState::CommaOrClose;
    }
}

/// Append one array element. Array frames receive the standard initial
/// block at creation; later growth quadruples capacity to cut the
/// reallocation chain of larger arrays.
#[inline]
pub(super) fn push_array_item<'a>(items: &mut Vec<Value<'a>>, v: Value<'a>) {
    let len = items.len();
    debug_assert!(items.capacity() >= INITIAL_ARRAY_CAPACITY);
    if len == items.capacity() {
        grow_array_items(items, len);
    }
    // SAFETY: capacity exceeds the length after the growth check above, so
    // the slot at `len` is uninitialized; writing it and publishing the new
    // length moves `v` into the vector.
    unsafe {
        items.as_mut_ptr().add(len).write(v);
        items.set_len(len + 1);
    }
}

/// Grow a non-empty array vector that is full at `len`. Arrays of arrays
/// grow by 8x: their elements are themselves allocations, so reallocation
/// copies dominate. Other arrays quadruple while at most 256 elements to
/// keep small allocations compact, then grow by 8x to halve copies for large
/// arrays.
#[inline(never)]
fn grow_array_items(items: &mut Vec<Value<'_>>, len: usize) {
    let arrays_of_arrays = matches!(items.first(), Some(Value::Array(_)));
    let additional = if arrays_of_arrays || len >= 256 {
        len.saturating_mul(7)
    } else {
        len.saturating_mul(3)
    };
    items.reserve(additional);
}
