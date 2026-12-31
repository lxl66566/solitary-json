//! Container frames and states for the stage-2 walk.

use crate::{
    Error,
    value::{Map, Value},
};

/// Array member state machine.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ArrState {
    /// Before the first element or `]`; an element or `]` may follow.
    FirstOrClose,
    /// After a comma: an element is required (`]` would be a trailing comma).
    Value,
    /// After an element: `,` or `]` may follow.
    CommaOrClose,
}

/// Object member state machine.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ObjState {
    /// Before the first key or `}`; a key or `}` may follow.
    FirstKeyOrClose,
    /// After a comma: a key is required (`}` would be a trailing comma).
    Key,
    /// A member value was read; `,` or `}` next.
    CommaOrClose,
}

pub(super) enum Frame<'a> {
    Array {
        items: Vec<Value<'a>>,
        state: ArrState,
    },
    Object {
        map: Map<'a>,
        state: ObjState,
        /// Value slot reserved by [`Map::insert_parser_slot`] for the member
        /// whose container value is being parsed; null before a child starts.
        pending_slot: *mut Value<'a>,
    },
}

/// Container transition performed outside the active frame borrow.
pub(super) enum Step {
    PushArray,
    PushObject,
    CloseArray,
    CloseObject,
}

/// Initial array capacity. Arrays holding several to a dozen items are
/// common in object lists; sizing the first block for them avoids a
/// reallocation chain past the initial block. Arrays past this capacity grow
/// through the array growth helper.
pub(super) const INITIAL_ARRAY_CAPACITY: usize = 16;

/// Initial capacity for an array nested inside another array whose first
/// element is itself an array (or for such a root array). Nested numeric
/// lists (coordinate rings and similar) are typically longer than mixed
/// arrays, and their elements are allocations, so a larger first block avoids
/// an early reallocation. 31 elements (992 bytes on 64-bit) stay inside the
/// common 1 KiB allocator size class; 32 elements (1024 bytes) enter the next
/// class.
pub(super) const NESTED_ARRAY_INITIAL_CAPACITY: usize = 31;

/// Initial object map capacity. Small objects dominate object-heavy corpora;
/// larger objects grow through [`Map::insert_from_parser`].
pub(super) const INITIAL_OBJECT_CAPACITY: usize = 4;

/// Syntax-error constructor using the full input for line/column reporting.
#[cold]
pub(super) fn syntax(message: &str, bytes: &[u8], offset: usize) -> Error {
    Error::syntax(message, bytes, offset)
}
