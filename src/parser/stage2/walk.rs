//! Explicit-stack structural walk building a DOM value.

use super::{
    arrays::{array_push_after, push_array_item, try_parse_flat_scalar_run},
    objects::{MemberNext, object_after_member},
    state::{
        ArrState, Frame, INITIAL_ARRAY_CAPACITY, INITIAL_OBJECT_CAPACITY,
        NESTED_ARRAY_INITIAL_CAPACITY, ObjState, Step, syntax,
    },
    strings::{SpanCursor, StringSpans, parse_string_spanned},
    tokens::{
        action, byte_actions, comma_follows, is_scalar_entry, is_token_entry, parse_token_at_byte,
        parse_token_classed_at_byte,
    },
};
use crate::{
    Error, ErrorKind, Result,
    parser::number,
    value::{MAX_DEPTH, Map, Value},
};

/// Build a DOM from the structural `index` and string span cursors of stage 1
/// over `bytes`.
///
/// The active container lives in a local frame and only enclosing containers
/// sit on the explicit stack, so scalar values, object members, and commas
/// update the current frame without indexing the stack. Runs of short flat
/// scalar arrays parse directly into the enclosing array; other containers
/// open and close through [`Step`], which moves the active frame across the
/// stack.
#[allow(clippy::too_many_lines)] // one explicit-stack walk keeps the error transitions together
pub(crate) fn build<'a>(
    bytes: &'a [u8],
    index: &[u32],
    spans: &mut StringSpans<'_>,
) -> Result<Value<'a>> {
    let Some(&first) = index.first() else {
        return Err(Error::at(ErrorKind::UnexpectedEof, bytes, bytes.len()));
    };
    // Local cursors leave their pointers promotable across the walk.
    let mut clean_spans = SpanCursor::new(spans.clean);
    let mut dirty_spans = SpanCursor::new(spans.dirty);
    let first_off = first as usize;
    debug_assert!(first_off < bytes.len());
    let first_b = bytes[first_off];
    // Root scalars finish immediately; root containers become the active
    // frame and enter the nested walk.
    let mut top = match first_b {
        b'}' => return Err(syntax("unexpected '}'", bytes, first_off)),
        b']' => return Err(syntax("unexpected ']'", bytes, first_off)),
        b',' => return Err(syntax("unexpected ','", bytes, first_off)),
        b':' => return Err(syntax("unexpected ':'", bytes, first_off)),
        b'"' => {
            let s = parse_string_spanned(bytes, first_off, &mut clean_spans, &mut dirty_spans)?;
            return finish_root(bytes, index, 1, Value::Str(s));
        },
        b'[' => {
            if MAX_DEPTH == 0 {
                return Err(Error::at(ErrorKind::DepthLimitExceeded, bytes, first_off));
            }
            // A non-empty root array receives its initial storage up front;
            // an empty or truncated root stays unallocated.
            let items = if let Some(&next) = index.get(1) {
                let nb = unsafe { *bytes.get_unchecked(next as usize) };
                if nb == b']' {
                    Vec::new()
                } else if nb == b'[' {
                    Vec::with_capacity(NESTED_ARRAY_INITIAL_CAPACITY)
                } else {
                    Vec::with_capacity(INITIAL_ARRAY_CAPACITY)
                }
            } else {
                Vec::new()
            };
            Frame::Array {
                items,
                state: ArrState::FirstOrClose,
            }
        },
        b'{' => {
            if MAX_DEPTH == 0 {
                return Err(Error::at(ErrorKind::DepthLimitExceeded, bytes, first_off));
            }
            Frame::Object {
                map: Map::with_capacity(INITIAL_OBJECT_CAPACITY),
                state: ObjState::FirstKeyOrClose,
                pending_slot: core::ptr::null_mut(),
            }
        },
        _ => {
            let v = parse_token_at_byte(bytes, first_off, first_b)?;
            return finish_root(bytes, index, 1, v);
        },
    };
    // Typical documents nest shallower than this; one upfront allocation
    // covers the whole walk.
    let mut stack: Vec<Frame<'a>> = Vec::with_capacity(16);
    let len = index.len();
    // The root entry guarantees `len >= 1`; `last_start` is the final valid
    // entry index.
    let last_start = len - 1;
    let mut idx = 1_usize;
    'walk: loop {
        if idx >= len {
            return Err(Error::at(ErrorKind::UnexpectedEof, bytes, bytes.len()));
        }
        // SAFETY: `idx < index.len()`; stage 1 emits offsets inside `bytes`.
        let off = unsafe { *index.get_unchecked(idx) } as usize;
        idx += 1;
        debug_assert!(off < bytes.len());
        let b = unsafe { *bytes.get_unchecked(off) };
        let step = 'dispatch: {
            match &mut top {
                Frame::Array { items, state } => match *state {
                    ArrState::FirstOrClose | ArrState::Value => match b {
                        b'[' => {
                            if stack.len() + 1 >= MAX_DEPTH {
                                return Err(Error::at(ErrorKind::DepthLimitExceeded, bytes, off));
                            }
                            if let Some(&next) = index.get(idx) {
                                // SAFETY: stage 1 emits offsets inside `bytes`.
                                let nb = unsafe { *bytes.get_unchecked(next as usize) };
                                if nb == b']' {
                                    idx += 1;
                                    array_push_after(
                                        items,
                                        state,
                                        Value::Array(Vec::new()),
                                        bytes,
                                        index,
                                        &mut idx,
                                    );
                                    continue 'walk;
                                }
                                if is_token_entry(nb)
                                    && try_parse_flat_scalar_run(
                                        items, state, &mut idx, bytes, index,
                                    )?
                                {
                                    continue 'walk;
                                }
                            }
                            break 'dispatch Step::PushArray;
                        },
                        b'{' => {
                            if stack.len() + 1 >= MAX_DEPTH {
                                return Err(Error::at(ErrorKind::DepthLimitExceeded, bytes, off));
                            }
                            if let Some(&next) = index.get(idx)
                                && unsafe { *bytes.get_unchecked(next as usize) } == b'}'
                            {
                                idx += 1;
                                array_push_after(
                                    items,
                                    state,
                                    Value::Object(Map::new()),
                                    bytes,
                                    index,
                                    &mut idx,
                                );
                                continue 'walk;
                            }
                            break 'dispatch Step::PushObject;
                        },
                        b']' => {
                            if *state == ArrState::FirstOrClose {
                                break 'dispatch Step::CloseArray;
                            }
                            return Err(syntax("expected value", bytes, off));
                        },
                        b'}' => {
                            return Err(syntax(
                                if *state == ArrState::FirstOrClose {
                                    "unexpected '}'"
                                } else {
                                    "expected value"
                                },
                                bytes,
                                off,
                            ));
                        },
                        b',' => {
                            return Err(syntax(
                                if *state == ArrState::FirstOrClose {
                                    "unexpected ','"
                                } else {
                                    "expected value"
                                },
                                bytes,
                                off,
                            ));
                        },
                        b':' => return Err(syntax("unexpected ':'", bytes, off)),
                        _ => {
                            // Consecutive scalar elements stay in this loop,
                            // consuming their separating commas directly.
                            let mut cur_off = off;
                            let mut cur_b = b;
                            loop {
                                let v = if cur_b == b'"' {
                                    Value::Str(parse_string_spanned(
                                        bytes,
                                        cur_off,
                                        &mut clean_spans,
                                        &mut dirty_spans,
                                    )?)
                                } else {
                                    parse_token_at_byte(bytes, cur_off, cur_b)?
                                };
                                push_array_item(items, v);
                                let Some(&next) = index.get(idx) else {
                                    *state = ArrState::CommaOrClose;
                                    continue 'walk;
                                };
                                let nb = unsafe { *bytes.get_unchecked(next as usize) };
                                if nb == b',' {
                                    idx += 1;
                                    let Some(&next) = index.get(idx) else {
                                        *state = ArrState::Value;
                                        continue 'walk;
                                    };
                                    let nb = unsafe { *bytes.get_unchecked(next as usize) };
                                    if is_scalar_entry(nb) {
                                        idx += 1;
                                        cur_off = next as usize;
                                        cur_b = nb;
                                        continue;
                                    }
                                    *state = ArrState::Value;
                                    continue 'walk;
                                }
                                if nb == b']' {
                                    idx += 1;
                                    break 'dispatch Step::CloseArray;
                                }
                                *state = ArrState::CommaOrClose;
                                continue 'walk;
                            }
                        },
                    },
                    ArrState::CommaOrClose => match b {
                        b']' => break 'dispatch Step::CloseArray,
                        b',' => {
                            *state = ArrState::Value;
                            continue 'walk;
                        },
                        b':' => return Err(syntax("unexpected ':'", bytes, off)),
                        _ => return Err(syntax("expected ',' or ']'", bytes, off)),
                    },
                },
                Frame::Object {
                    map,
                    state,
                    pending_slot,
                } => match *state {
                    ObjState::FirstKeyOrClose | ObjState::Key => match b {
                        b'"' => {
                            // Members whose values are scalars or empty
                            // containers stay in this loop, consuming keys,
                            // colons, and separating commas directly.
                            let mut cur_off = off;
                            loop {
                                let key = parse_string_spanned(
                                    bytes,
                                    cur_off,
                                    &mut clean_spans,
                                    &mut dirty_spans,
                                )?;
                                if idx >= last_start {
                                    if idx >= len {
                                        return Err(Error::at(
                                            ErrorKind::UnexpectedEof,
                                            bytes,
                                            bytes.len(),
                                        ));
                                    }
                                    // SAFETY: `idx < index.len()`; stage 1
                                    // emits offsets inside `bytes`.
                                    let colon_off = unsafe { *index.get_unchecked(idx) } as usize;
                                    debug_assert!(colon_off < bytes.len());
                                    if unsafe { *bytes.get_unchecked(colon_off) } != b':' {
                                        return Err(syntax("expected ':'", bytes, colon_off));
                                    }
                                    return Err(Error::at(
                                        ErrorKind::UnexpectedEof,
                                        bytes,
                                        bytes.len(),
                                    ));
                                }
                                // SAFETY: `idx + 1 < index.len()`; stage 1
                                // emits offsets inside `bytes`.
                                let colon_off = unsafe { *index.get_unchecked(idx) } as usize;
                                let value_off = unsafe { *index.get_unchecked(idx + 1) } as usize;
                                idx += 2;
                                debug_assert!(colon_off < bytes.len() && value_off < bytes.len());
                                if unsafe { *bytes.get_unchecked(colon_off) } != b':' {
                                    return Err(syntax("expected ':'", bytes, colon_off));
                                }
                                let value_b = unsafe { *bytes.get_unchecked(value_off) };
                                let next_key = {
                                    let value = if value_b.wrapping_sub(b'0') <= 9 {
                                        number::parse_at(bytes, value_off)?
                                    } else if value_b == b'"' {
                                        Value::Str(parse_string_spanned(
                                            bytes,
                                            value_off,
                                            &mut clean_spans,
                                            &mut dirty_spans,
                                        )?)
                                    } else {
                                        let value_actions = byte_actions(value_b);
                                        if value_actions & action::TOKEN_MASK != 0 {
                                            parse_token_classed_at_byte(
                                                bytes,
                                                value_off,
                                                value_actions,
                                            )?
                                        } else if value_actions & action::ARRAY_OPEN != 0 {
                                            if stack.len() + 1 >= MAX_DEPTH {
                                                return Err(Error::at(
                                                    ErrorKind::DepthLimitExceeded,
                                                    bytes,
                                                    value_off,
                                                ));
                                            }
                                            // SAFETY: `idx <= last_start` keeps the
                                            // index read in bounds; stage 1 emits
                                            // offsets inside `bytes`.
                                            if idx <= last_start
                                                && unsafe {
                                                    *bytes.get_unchecked(
                                                        *index.get_unchecked(idx) as usize
                                                    )
                                                } == b']'
                                            {
                                                idx += 1;
                                                Value::Array(Vec::new())
                                            } else {
                                                *pending_slot = map.insert_parser_slot(key);
                                                break 'dispatch Step::PushArray;
                                            }
                                        } else if value_actions & action::OBJECT_OPEN != 0 {
                                            if stack.len() + 1 >= MAX_DEPTH {
                                                return Err(Error::at(
                                                    ErrorKind::DepthLimitExceeded,
                                                    bytes,
                                                    value_off,
                                                ));
                                            }
                                            // SAFETY: `idx <= last_start` keeps the
                                            // index read in bounds; stage 1 emits
                                            // offsets inside `bytes`.
                                            if idx <= last_start
                                                && unsafe {
                                                    *bytes.get_unchecked(
                                                        *index.get_unchecked(idx) as usize
                                                    )
                                                } == b'}'
                                            {
                                                idx += 1;
                                                Value::Object(Map::new())
                                            } else {
                                                *pending_slot = map.insert_parser_slot(key);
                                                break 'dispatch Step::PushObject;
                                            }
                                        } else {
                                            return Err(syntax("expected value", bytes, value_off));
                                        }
                                    };
                                    map.insert_from_parser(key, value);
                                    object_after_member(bytes, index, &mut idx, state, last_start)
                                };
                                match next_key {
                                    MemberNext::Key(next) => cur_off = next,
                                    MemberNext::Close => break 'dispatch Step::CloseObject,
                                    MemberNext::Other => continue 'walk,
                                }
                            }
                        },
                        b'}' => {
                            if *state == ObjState::FirstKeyOrClose {
                                break 'dispatch Step::CloseObject;
                            }
                            return Err(syntax("expected string key", bytes, off));
                        },
                        _ => {
                            let message = if *state == ObjState::FirstKeyOrClose && b == b',' {
                                "unexpected ','"
                            } else {
                                "expected string key"
                            };
                            return Err(syntax(message, bytes, off));
                        },
                    },
                    ObjState::CommaOrClose => match b {
                        b',' => {
                            *state = ObjState::Key;
                            continue 'walk;
                        },
                        b'}' => break 'dispatch Step::CloseObject,
                        _ => return Err(syntax("expected ',' or '}'", bytes, off)),
                    },
                },
            }
        };
        match step {
            Step::PushArray => {
                let capacity = if matches!(&top, Frame::Array { .. })
                    && index
                        .get(idx)
                        .is_some_and(|&next| unsafe { *bytes.get_unchecked(next as usize) } == b'[')
                {
                    NESTED_ARRAY_INITIAL_CAPACITY
                } else {
                    INITIAL_ARRAY_CAPACITY
                };
                let child = Frame::Array {
                    items: Vec::with_capacity(capacity),
                    state: ArrState::FirstOrClose,
                };
                let parent = core::mem::replace(&mut top, child);
                stack.push(parent);
            },
            Step::PushObject => {
                let child = Frame::Object {
                    map: Map::with_capacity(INITIAL_OBJECT_CAPACITY),
                    state: ObjState::FirstKeyOrClose,
                    pending_slot: core::ptr::null_mut(),
                };
                let parent = core::mem::replace(&mut top, child);
                stack.push(parent);
            },
            Step::CloseArray => {
                let Frame::Array { items, .. } = top else {
                    unreachable!("array close matched an array frame");
                };
                let Some(parent) = stack.pop() else {
                    return finish_root(bytes, index, idx, Value::Array(items));
                };
                top = parent;
                deliver_and_advance(&mut top, Value::Array(items), bytes, index, &mut idx);
            },
            Step::CloseObject => {
                let Frame::Object { map, .. } = top else {
                    unreachable!("object close matched an object frame");
                };
                let Some(parent) = stack.pop() else {
                    return finish_root(bytes, index, idx, Value::Object(map));
                };
                top = parent;
                deliver_and_advance(&mut top, Value::Object(map), bytes, index, &mut idx);
            },
        }
    }
}

/// Finish a top-level value: only separators may follow, so any further
/// index entry is a trailing-character error at its offset.
fn finish_root<'a>(
    bytes: &[u8],
    index: &[u32],
    next: usize,
    value: Value<'a>,
) -> Result<Value<'a>> {
    if let Some(&entry) = index.get(next) {
        return Err(Error::at(
            ErrorKind::TrailingCharacters,
            bytes,
            entry as usize,
        ));
    }
    Ok(value)
}

/// Attach a completed nested container to its parent frame and consume a
/// following comma.
#[inline(always)]
#[allow(clippy::inline_always)] // removes the per-container call from the hot walk
fn deliver_and_advance<'a>(
    parent: &mut Frame<'a>,
    value: Value<'a>,
    bytes: &[u8],
    index: &[u32],
    idx: &mut usize,
) {
    match parent {
        Frame::Array { items, state } => {
            array_push_after(items, state, value, bytes, index, idx);
        },
        Frame::Object {
            state,
            pending_slot,
            ..
        } => {
            debug_assert!(!pending_slot.is_null());
            // SAFETY: the slot was reserved by this frame's map before the
            // child container started and the map was not modified since.
            unsafe { Map::set_parser_slot(*pending_slot, value) };
            if comma_follows(bytes, index, *idx) {
                *idx += 1;
                *state = ObjState::Key;
            } else {
                *state = ObjState::CommaOrClose;
            }
        },
    }
}
