//! Object member transitions for stage 2.

use super::state::ObjState;

/// What follows a completed object member.
pub(super) enum MemberNext {
    /// The next member key starts at this offset, already consumed.
    Key(usize),
    /// The object's closing brace was consumed.
    Close,
    /// The structural walk handles the next entry.
    Other,
}

/// Transition an object frame after a completed member. Consumes a following
/// comma and, when the next entry is a quoted key, consumes and returns its
/// offset so the caller can continue the member loop. A directly following
/// `}` is consumed and reported as [`MemberNext::Close`].
#[inline(always)]
#[allow(clippy::inline_always)] // keeps the member transition in the object loop
pub(super) fn object_after_member(
    bytes: &[u8],
    index: &[u32],
    idx: &mut usize,
    state: &mut ObjState,
) -> MemberNext {
    let at = *idx;
    let len = index.len();
    if at + 1 < len {
        // SAFETY: `at + 1 < index.len()`; stage 1 emits offsets inside
        // `bytes`.
        let cur_off = unsafe { *index.get_unchecked(at) } as usize;
        let cur_b = unsafe { *bytes.get_unchecked(cur_off) };
        if cur_b == b',' {
            let next = unsafe { *index.get_unchecked(at + 1) };
            if unsafe { *bytes.get_unchecked(next as usize) } == b'"' {
                *idx = at + 2;
                return MemberNext::Key(next as usize);
            }
            *idx = at + 1;
            *state = ObjState::Key;
            return MemberNext::Other;
        }
        if cur_b == b'}' {
            *idx = at + 1;
            *state = ObjState::CommaOrClose;
            return MemberNext::Close;
        }
        *state = ObjState::CommaOrClose;
        return MemberNext::Other;
    }
    if at < len {
        // SAFETY: `at < index.len()`; stage 1 emits offsets inside `bytes`.
        let cur_off = unsafe { *index.get_unchecked(at) } as usize;
        let cur_b = unsafe { *bytes.get_unchecked(cur_off) };
        if cur_b == b',' {
            *idx = at + 1;
            *state = ObjState::Key;
            return MemberNext::Other;
        }
        if cur_b == b'}' {
            *idx = at + 1;
            *state = ObjState::CommaOrClose;
            return MemberNext::Close;
        }
    }
    *state = ObjState::CommaOrClose;
    MemberNext::Other
}
