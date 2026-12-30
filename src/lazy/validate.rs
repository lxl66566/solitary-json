//! Document validation and path selection in a single structural walk.

use super::{
    number::{complete_token_at, token_byte, validate_number_at, validate_number_from_digit},
    path::{array_wanted, key_matches_meta},
    string::StringValidator,
    syntax,
};
use crate::{
    Error, ErrorKind, MAX_DEPTH, Result,
    parser::{stage1::Span, stage2},
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum FrameState {
    ArrayFirstOrClose,
    ArrayValue,
    ArrayCommaOrClose,
    ObjectFirstKeyOrClose,
    ObjectKey,
    ObjectValue,
    ObjectCommaOrClose,
}

/// How the active container relates to the requested path.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    /// Not on the selected path; no descendant can be selected.
    Plain,
    /// On the selected path with further segments still to match.
    OnPath,
    /// Selected value container at the end of the path.
    Target,
}

#[derive(Clone, Copy)]
struct Frame {
    state: FrameState,
    role: Role,
    pending_match: bool,
    wanted: u32,
    count: u32,
}

impl Frame {
    fn array(state: FrameState, role: Role, wanted: u32) -> Self {
        Self {
            state,
            role,
            pending_match: false,
            wanted,
            count: 0,
        }
    }

    fn object(state: FrameState, role: Role) -> Self {
        Self {
            state,
            role,
            pending_match: false,
            wanted: u32::MAX,
            count: 0,
        }
    }
}

/// Complete a value in the parent container and consume its following comma,
/// saving the separate comma dispatch iteration for the next member.
#[inline]
fn complete_value(bytes: &[u8], index: &[u32], idx: &mut usize, frame: &mut Frame) {
    let comma_state = match frame.state {
        FrameState::ArrayFirstOrClose | FrameState::ArrayValue | FrameState::ArrayCommaOrClose => {
            FrameState::ArrayValue
        },
        FrameState::ObjectFirstKeyOrClose
        | FrameState::ObjectKey
        | FrameState::ObjectValue
        | FrameState::ObjectCommaOrClose => FrameState::ObjectKey,
    };
    frame.pending_match = false;
    if *idx < index.len() {
        // SAFETY: `*idx < index.len()`, and stage 1 offsets lie inside `bytes`.
        let entry = unsafe { *index.get_unchecked(*idx) } as usize;
        if unsafe { *bytes.get_unchecked(entry) } == b',' {
            frame.state = comma_state;
            *idx += 1;
            return;
        }
    }
    frame.state = match frame.state {
        FrameState::ArrayFirstOrClose | FrameState::ArrayValue | FrameState::ArrayCommaOrClose => {
            FrameState::ArrayCommaOrClose
        },
        FrameState::ObjectFirstKeyOrClose
        | FrameState::ObjectKey
        | FrameState::ObjectValue
        | FrameState::ObjectCommaOrClose => FrameState::ObjectCommaOrClose,
    };
}

/// Target selected during validation: its index position and, for container
/// targets, the source offset just past its closing bracket.
#[derive(Clone, Copy)]
pub(super) struct Located {
    pub(super) pos: usize,
    pub(super) container_end: Option<usize>,
}

/// Validate a complete document over the stage-1 index and locate the value at
/// `path` in the same walk. State transitions and error locations mirror stage
/// 2; selection follows the last duplicate key at every path level.
// Out of line keeps this loop's codegen independent of the key-matching code
// inlined into `get`; inlining it added an instruction per object key.
#[inline(never)]
#[allow(clippy::too_many_lines, clippy::needless_continue)] // one explicit-stack walk keeps the error transitions together
pub(super) fn validate_and_locate(
    bytes: &[u8],
    index: &[u32],
    clean: &[Span],
    dirty: &[Span],
    path: &[&str],
) -> Result<Option<Located>> {
    let mut strings = StringValidator::new(bytes, clean, dirty);
    let path_len = path.len();
    let Some(&first) = index.first() else {
        return Err(Error::at_inline(
            ErrorKind::UnexpectedEof,
            bytes,
            bytes.len(),
        ));
    };
    let first_off = first as usize;
    let mut target_pos: Option<usize> = None;
    let mut target_end: Option<usize> = None;
    let mut top = match bytes[first_off] {
        b'}' => return Err(syntax("unexpected '}'", bytes, first_off)),
        b']' => return Err(syntax("unexpected ']'", bytes, first_off)),
        b',' => return Err(syntax("unexpected ','", bytes, first_off)),
        b':' => return Err(syntax("unexpected ':'", bytes, first_off)),
        b'"' => {
            strings.validate(first_off)?;
            if path_len == 0 {
                target_pos = Some(0);
            }
            finish_root(bytes, index, 1)?;
            return Ok(locate(target_pos, target_end));
        },
        b'[' => {
            if MAX_DEPTH == 0 {
                return Err(Error::at_inline(
                    ErrorKind::DepthLimitExceeded,
                    bytes,
                    first_off,
                ));
            }
            let (role, wanted) = if path_len == 0 {
                target_pos = Some(0);
                (Role::Target, u32::MAX)
            } else {
                (Role::OnPath, array_wanted(path[0]))
            };
            Frame::array(FrameState::ArrayFirstOrClose, role, wanted)
        },
        b'{' => {
            if MAX_DEPTH == 0 {
                return Err(Error::at_inline(
                    ErrorKind::DepthLimitExceeded,
                    bytes,
                    first_off,
                ));
            }
            let role = if path_len == 0 {
                target_pos = Some(0);
                Role::Target
            } else {
                Role::OnPath
            };
            Frame::object(FrameState::ObjectFirstKeyOrClose, role)
        },
        _ => {
            validate_root_token(bytes, first_off)?;
            if path_len == 0 {
                target_pos = Some(0);
            }
            finish_root(bytes, index, 1)?;
            return Ok(locate(target_pos, target_end));
        },
    };
    // Enclosing frames sit on the stack; the active frame stays in a local so
    // the per-entry walk avoids a stack index and copy.
    let mut stack: Vec<Frame> = Vec::with_capacity(16);
    let len = index.len();
    let mut idx = 1_usize;
    while idx < len {
        // SAFETY: `idx < len`, and stage 1 emits offsets inside `bytes`.
        let off = unsafe { *index.get_unchecked(idx) } as usize;
        idx += 1;
        let b = unsafe { *bytes.get_unchecked(off) };
        match b {
            b'[' => {
                check_value_position(&top, bytes, off)?;
                if stack.len() + 1 >= MAX_DEPTH {
                    return Err(Error::at_inline(ErrorKind::DepthLimitExceeded, bytes, off));
                }
                let candidate = take_candidate(&mut top);
                let level = stack.len() + 1;
                let role = select_value(
                    candidate,
                    level,
                    path_len,
                    idx - 1,
                    &mut target_pos,
                    &mut target_end,
                );
                let wanted = if role == Role::OnPath {
                    array_wanted(path[level])
                } else {
                    u32::MAX
                };
                if role == Role::OnPath {
                    stack.push(top);
                    top = Frame::array(FrameState::ArrayFirstOrClose, role, wanted);
                    continue;
                }
                // Empty and all-scalar arrays off the selected path validate
                // without pushing a frame; other shapes fall back to the
                // generic walk.
                let is_target = role == Role::Target;
                let fallback = 'flat: {
                    let mut state = FrameState::ArrayFirstOrClose;
                    let mut pos = idx;
                    if pos >= len {
                        break 'flat Some((pos, state));
                    }
                    // SAFETY: `pos < len`; stage 1 offsets lie inside `bytes`.
                    let mut elem_off = unsafe { *index.get_unchecked(pos) } as usize;
                    let mut elem_b = unsafe { *bytes.get_unchecked(elem_off) };
                    if elem_b == b']' {
                        if is_target {
                            target_end = Some(elem_off + 1);
                        }
                        idx = pos + 1;
                        complete_value(bytes, index, &mut idx, &mut top);
                        break 'flat None;
                    }
                    loop {
                        if !validate_flat_scalar(bytes, elem_off, elem_b, &mut strings)? {
                            break 'flat Some((pos, state));
                        }
                        pos += 1;
                        if pos >= len {
                            state = FrameState::ArrayCommaOrClose;
                            break 'flat Some((pos, state));
                        }
                        // SAFETY: `pos < len`.
                        let sep_off = unsafe { *index.get_unchecked(pos) } as usize;
                        let sep_b = unsafe { *bytes.get_unchecked(sep_off) };
                        if sep_b == b']' {
                            if is_target {
                                target_end = Some(sep_off + 1);
                            }
                            idx = pos + 1;
                            complete_value(bytes, index, &mut idx, &mut top);
                            break 'flat None;
                        }
                        if sep_b != b',' {
                            state = FrameState::ArrayCommaOrClose;
                            break 'flat Some((pos, state));
                        }
                        pos += 1;
                        if pos >= len {
                            state = FrameState::ArrayValue;
                            break 'flat Some((pos, state));
                        }
                        // SAFETY: `pos < len`.
                        elem_off = unsafe { *index.get_unchecked(pos) } as usize;
                        elem_b = unsafe { *bytes.get_unchecked(elem_off) };
                        state = FrameState::ArrayValue;
                    }
                };
                if let Some((pos, state)) = fallback {
                    idx = pos;
                    stack.push(top);
                    top = Frame::array(state, role, wanted);
                }
                continue;
            },
            b'{' => {
                check_value_position(&top, bytes, off)?;
                if stack.len() + 1 >= MAX_DEPTH {
                    return Err(Error::at_inline(ErrorKind::DepthLimitExceeded, bytes, off));
                }
                let candidate = take_candidate(&mut top);
                let level = stack.len() + 1;
                let role = select_value(
                    candidate,
                    level,
                    path_len,
                    idx - 1,
                    &mut target_pos,
                    &mut target_end,
                );
                stack.push(top);
                top = Frame::object(FrameState::ObjectFirstKeyOrClose, role);
            },
            b']' => {
                check_array_close(&top, bytes, off)?;
                if top.role == Role::Target {
                    target_end = Some(off + 1);
                }
                if let Some(parent) = stack.pop() {
                    top = parent;
                    complete_value(bytes, index, &mut idx, &mut top);
                } else {
                    finish_root(bytes, index, idx)?;
                    return Ok(locate(target_pos, target_end));
                }
            },
            b'}' => {
                check_object_close(&top, bytes, off)?;
                if top.role == Role::Target {
                    target_end = Some(off + 1);
                }
                if let Some(parent) = stack.pop() {
                    top = parent;
                    complete_value(bytes, index, &mut idx, &mut top);
                } else {
                    finish_root(bytes, index, idx)?;
                    return Ok(locate(target_pos, target_end));
                }
            },
            b',' => match top.state {
                FrameState::ArrayFirstOrClose
                | FrameState::ArrayValue
                | FrameState::ArrayCommaOrClose => {
                    advance_array_comma(&mut top.state, bytes, off)?;
                },
                FrameState::ObjectFirstKeyOrClose
                | FrameState::ObjectKey
                | FrameState::ObjectValue
                | FrameState::ObjectCommaOrClose => {
                    advance_object_comma(&mut top.state, bytes, off)?;
                },
            },
            b':' => advance_colon(&top, bytes, off)?,
            b'"' => {
                if let FrameState::ObjectFirstKeyOrClose | FrameState::ObjectKey = top.state {
                    let mut key_off = off;
                    loop {
                        let meta = if top.role == Role::OnPath {
                            Some(strings.validate_meta(key_off)?)
                        } else {
                            strings.validate(key_off)?;
                            None
                        };
                        if idx >= len {
                            return Err(Error::at_inline(
                                ErrorKind::UnexpectedEof,
                                bytes,
                                bytes.len(),
                            ));
                        }
                        // SAFETY: `idx < len`, and stage 1 emits offsets inside `bytes`.
                        let colon_off = unsafe { *index.get_unchecked(idx) } as usize;
                        idx += 1;
                        if unsafe { *bytes.get_unchecked(colon_off) } != b':' {
                            return Err(syntax("expected ':'", bytes, colon_off));
                        }
                        let matched = match meta {
                            Some(meta) => {
                                key_matches_meta(bytes, key_off, meta, path[stack.len()])?
                            },
                            None => false,
                        };
                        top.state = FrameState::ObjectValue;
                        top.pending_match = matched;
                        // Inline scalar and string values so runs of simple
                        // members stay in this loop; containers and malformed
                        // entries return to the structural dispatch.
                        if idx >= len {
                            break;
                        }
                        let value_pos = idx;
                        let value_off = unsafe { *index.get_unchecked(value_pos) } as usize;
                        let value_b = unsafe { *bytes.get_unchecked(value_off) };
                        if value_b != b'"' && !token_byte(value_b) {
                            break;
                        }
                        idx = value_pos + 1;
                        let candidate = take_candidate(&mut top);
                        let level = stack.len() + 1;
                        select_value(
                            candidate,
                            level,
                            path_len,
                            value_pos,
                            &mut target_pos,
                            &mut target_end,
                        );
                        if value_b == b'"' {
                            strings.validate(value_off)?;
                        } else {
                            validate_token_at(bytes, value_off, value_b)?;
                        }
                        complete_value(bytes, index, &mut idx, &mut top);
                        if let FrameState::ObjectKey = top.state
                            && idx < len
                        {
                            let next_off = unsafe { *index.get_unchecked(idx) } as usize;
                            if unsafe { *bytes.get_unchecked(next_off) } == b'"' {
                                key_off = next_off;
                                idx += 1;
                                continue;
                            }
                        }
                        break;
                    }
                } else {
                    check_value_position(&top, bytes, off)?;
                    let candidate = take_candidate(&mut top);
                    let level = stack.len() + 1;
                    select_value(
                        candidate,
                        level,
                        path_len,
                        idx - 1,
                        &mut target_pos,
                        &mut target_end,
                    );
                    strings.validate(off)?;
                    complete_value(bytes, index, &mut idx, &mut top);
                }
            },
            _ => match top.state {
                FrameState::ArrayFirstOrClose | FrameState::ArrayValue => {
                    let candidate = take_candidate(&mut top);
                    let level = stack.len() + 1;
                    select_value(
                        candidate,
                        level,
                        path_len,
                        idx - 1,
                        &mut target_pos,
                        &mut target_end,
                    );
                    validate_token_at(bytes, off, b)?;
                    // Bare tokens in arrays usually form comma-separated runs
                    // (coordinate pairs, numeric vectors); consume them without
                    // returning to the structural dispatch.
                    let mut state = FrameState::ArrayCommaOrClose;
                    while idx < len {
                        // SAFETY: `idx < len`, and stage 1 emits offsets inside `bytes`.
                        let sep_off = unsafe { *index.get_unchecked(idx) } as usize;
                        if unsafe { *bytes.get_unchecked(sep_off) } != b',' {
                            break;
                        }
                        if idx + 1 >= len {
                            idx += 1;
                            state = FrameState::ArrayValue;
                            break;
                        }
                        // SAFETY: `idx + 1 < len`, offsets lie inside `bytes`.
                        let next_off = unsafe { *index.get_unchecked(idx + 1) } as usize;
                        let next_b = unsafe { *bytes.get_unchecked(next_off) };
                        if !token_byte(next_b) {
                            idx += 1;
                            state = FrameState::ArrayValue;
                            break;
                        }
                        idx += 2;
                        let candidate = take_candidate(&mut top);
                        let level = stack.len() + 1;
                        select_value(
                            candidate,
                            level,
                            path_len,
                            idx - 1,
                            &mut target_pos,
                            &mut target_end,
                        );
                        validate_token_at(bytes, next_off, next_b)?;
                    }
                    top.state = state;
                },
                FrameState::ObjectValue => {
                    let candidate = take_candidate(&mut top);
                    let level = stack.len() + 1;
                    select_value(
                        candidate,
                        level,
                        path_len,
                        idx - 1,
                        &mut target_pos,
                        &mut target_end,
                    );
                    validate_token_at(bytes, off, b)?;
                    complete_value(bytes, index, &mut idx, &mut top);
                },
                FrameState::ArrayCommaOrClose => {
                    return Err(syntax("expected ',' or ']'", bytes, off));
                },
                FrameState::ObjectFirstKeyOrClose | FrameState::ObjectKey => {
                    return Err(syntax("expected string key", bytes, off));
                },
                FrameState::ObjectCommaOrClose => {
                    return Err(syntax("expected ',' or '}'", bytes, off));
                },
            },
        }
    }
    Err(Error::at_inline(
        ErrorKind::UnexpectedEof,
        bytes,
        bytes.len(),
    ))
}

#[inline]
fn locate(pos: Option<usize>, container_end: Option<usize>) -> Option<Located> {
    pos.map(|pos| Located { pos, container_end })
}

/// Whether the active container's next value matches the next path level, and
/// advance the container's element counter or consume its pending key match.
#[inline]
fn take_candidate(frame: &mut Frame) -> bool {
    match frame.state {
        FrameState::ArrayFirstOrClose | FrameState::ArrayValue => {
            if frame.role == Role::OnPath {
                let matches = frame.count == frame.wanted;
                frame.count += 1;
                matches
            } else {
                false
            }
        },
        FrameState::ObjectValue => {
            let matches = frame.pending_match;
            frame.pending_match = false;
            matches
        },
        _ => false,
    }
}

/// Apply a path-match decision at value position `value_pos` of path level
/// `level`, clearing any deeper selection when a later duplicate overrides it.
#[inline]
fn select_value(
    candidate: bool,
    level: usize,
    path_len: usize,
    value_pos: usize,
    target_pos: &mut Option<usize>,
    target_end: &mut Option<usize>,
) -> Role {
    if !candidate {
        return Role::Plain;
    }
    *target_pos = None;
    *target_end = None;
    if level == path_len {
        *target_pos = Some(value_pos);
        Role::Target
    } else {
        Role::OnPath
    }
}

/// Root bare-token validation, kept out of line so the root branch does not
/// duplicate the token walk inside the main validator.
#[inline(never)]
fn validate_root_token(bytes: &[u8], off: usize) -> Result<()> {
    let _ = stage2::parse_token_at(bytes, off)?;
    Ok(())
}

/// Validate one flat-array scalar element at `open`; `false` means the byte
/// is not a scalar value starter and the caller falls back to the frame walk.
#[inline(always)]
#[allow(clippy::inline_always)] // keeps flat scalar arrays in one loop
fn validate_flat_scalar(
    bytes: &[u8],
    open: usize,
    b: u8,
    strings: &mut StringValidator<'_>,
) -> Result<bool> {
    let digit = b.wrapping_sub(b'0');
    if digit <= 9 {
        validate_number_from_digit(bytes, open, open, digit)?;
        return Ok(true);
    }
    if b == b'"' {
        strings.validate(open)?;
        return Ok(true);
    }
    if b == b'-' {
        validate_number_at(bytes, open, b)?;
        return Ok(true);
    }
    if token_byte(b) {
        validate_token_at(bytes, open, b)?;
        return Ok(true);
    }
    Ok(false)
}

/// Validate a bare token in value position without materializing a DOM
/// value. Phase 2 reports the same number grammar and overflow errors through
/// [`number::parse_prefix`](crate::parser::number::parse_prefix) and treats any other bare token as an unknown
/// literal.
#[inline(always)]
#[allow(clippy::inline_always)] // folds token validation into both value dispatch sites
fn validate_token_at(bytes: &[u8], off: usize, b: u8) -> Result<()> {
    let first_digit = b.wrapping_sub(b'0');
    if first_digit <= 9 {
        return validate_number_from_digit(bytes, off, off, first_digit);
    }
    match b {
        b'-' | b'+' | b'.' => validate_number_at(bytes, off, b),
        b't' if complete_token_at(bytes, off, b"true") => Ok(()),
        b'f' if complete_token_at(bytes, off, b"false") => Ok(()),
        b'n' if complete_token_at(bytes, off, b"null") => Ok(()),
        _ => Err(syntax("unknown literal", bytes, off)),
    }
}

fn finish_root(bytes: &[u8], index: &[u32], next: usize) -> Result<()> {
    if let Some(&entry) = index.get(next) {
        return Err(Error::at_inline(
            ErrorKind::TrailingCharacters,
            bytes,
            entry as usize,
        ));
    }
    Ok(())
}

fn check_value_position(frame: &Frame, bytes: &[u8], off: usize) -> Result<()> {
    match frame.state {
        FrameState::ArrayFirstOrClose | FrameState::ArrayValue | FrameState::ObjectValue => Ok(()),
        FrameState::ArrayCommaOrClose => Err(syntax("expected ',' or ']'", bytes, off)),
        FrameState::ObjectFirstKeyOrClose | FrameState::ObjectKey => {
            Err(syntax("expected string key", bytes, off))
        },
        FrameState::ObjectCommaOrClose => Err(syntax("expected ',' or '}'", bytes, off)),
    }
}

fn check_array_close(frame: &Frame, bytes: &[u8], off: usize) -> Result<()> {
    match frame.state {
        FrameState::ArrayFirstOrClose | FrameState::ArrayCommaOrClose => Ok(()),
        FrameState::ArrayValue | FrameState::ObjectValue => {
            Err(syntax("expected value", bytes, off))
        },
        FrameState::ObjectFirstKeyOrClose | FrameState::ObjectKey => {
            Err(syntax("expected string key", bytes, off))
        },
        FrameState::ObjectCommaOrClose => Err(syntax("expected ',' or '}'", bytes, off)),
    }
}

fn check_object_close(frame: &Frame, bytes: &[u8], off: usize) -> Result<()> {
    match frame.state {
        FrameState::ObjectFirstKeyOrClose | FrameState::ObjectCommaOrClose => Ok(()),
        FrameState::ObjectKey => Err(syntax("expected string key", bytes, off)),
        FrameState::ObjectValue | FrameState::ArrayValue => {
            Err(syntax("expected value", bytes, off))
        },
        FrameState::ArrayFirstOrClose => Err(syntax("unexpected '}'", bytes, off)),
        FrameState::ArrayCommaOrClose => Err(syntax("expected ',' or ']'", bytes, off)),
    }
}

fn advance_array_comma(state: &mut FrameState, bytes: &[u8], off: usize) -> Result<()> {
    match *state {
        FrameState::ArrayCommaOrClose => {
            *state = FrameState::ArrayValue;
            Ok(())
        },
        FrameState::ArrayFirstOrClose => Err(syntax("unexpected ','", bytes, off)),
        FrameState::ArrayValue => Err(syntax("expected value", bytes, off)),
        _ => unreachable!("array comma called on an object frame"),
    }
}

fn advance_object_comma(state: &mut FrameState, bytes: &[u8], off: usize) -> Result<()> {
    match *state {
        FrameState::ObjectCommaOrClose => {
            *state = FrameState::ObjectKey;
            Ok(())
        },
        FrameState::ObjectFirstKeyOrClose => Err(syntax("unexpected ','", bytes, off)),
        FrameState::ObjectKey => Err(syntax("expected string key", bytes, off)),
        FrameState::ObjectValue => Err(syntax("expected value", bytes, off)),
        _ => unreachable!("object comma called on an array frame"),
    }
}

fn advance_colon(frame: &Frame, bytes: &[u8], off: usize) -> Result<()> {
    match frame.state {
        FrameState::ObjectFirstKeyOrClose | FrameState::ObjectKey => {
            Err(syntax("expected string key", bytes, off))
        },
        FrameState::ObjectValue => Err(syntax("expected value", bytes, off)),
        FrameState::ObjectCommaOrClose => Err(syntax("expected ',' or '}'", bytes, off)),
        FrameState::ArrayFirstOrClose | FrameState::ArrayValue | FrameState::ArrayCommaOrClose => {
            Err(syntax("unexpected ':'", bytes, off))
        },
    }
}
