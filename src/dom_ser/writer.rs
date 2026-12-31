//! Explicit-stack DOM walker and the shared `Writer` core.

#![allow(clippy::inline_always)]

use core::mem::MaybeUninit;

use super::{
    escape::{needs_escape, write_escaped_append},
    sink::{Sink, VecSink},
};
use crate::value::{MAX_DEPTH, Map, MapRepr, Str, Value};

/// Indent run for pretty mode: two spaces per level, covering every nesting
/// depth the parser accepts ([`MAX_DEPTH`]); deeper hand-built indentation
/// falls back to writing the remainder byte by byte.
const SPACE_CACHE: [u8; 2 * MAX_DEPTH] = [b' '; 2 * MAX_DEPTH];

/// Open container whose remaining items still need to be written by the DOM
/// walker. The walker keeps these on an explicit stack so nesting depth costs
/// no call stack.
///
/// Frames hold the unvisited items directly (a slice for arrays, an iterator
/// for objects) so resuming a container needs no index arithmetic or bounds
/// checks.
enum Frame<'v> {
    ObjectSmall {
        iter: core::slice::Iter<'v, (Str<'v>, Value<'v>)>,
    },
    Array {
        items: &'v [Value<'v>],
    },
    ObjectLarge {
        iter: indexmap::map::Iter<'v, Str<'v>, Value<'v>>,
    },
}

/// Entry cursor for the object frame variants. The concrete small and large
/// cursor types keep object serialization free of a per-entry representation
/// branch.
trait ObjectIter<'v>: Sized {
    fn next_entry(&mut self) -> Option<(&'v Str<'v>, &'v Value<'v>)>;

    fn into_frame(self) -> Frame<'v>;
}

impl<'v> ObjectIter<'v> for core::slice::Iter<'v, (Str<'v>, Value<'v>)> {
    #[inline(always)]
    fn next_entry(&mut self) -> Option<(&'v Str<'v>, &'v Value<'v>)> {
        self.next().map(|(key, value)| (key, value))
    }

    fn into_frame(self) -> Frame<'v> {
        Frame::ObjectSmall { iter: self }
    }
}

impl<'v> ObjectIter<'v> for indexmap::map::Iter<'v, Str<'v>, Value<'v>> {
    #[inline(always)]
    fn next_entry(&mut self) -> Option<(&'v Str<'v>, &'v Value<'v>)> {
        self.next()
    }

    fn into_frame(self) -> Frame<'v> {
        Frame::ObjectLarge { iter: self }
    }
}

/// Nesting frames held inline before the walker spills to a heap vector.
/// Typical documents stay within this depth and pay no allocation; deeper
/// hand-built values spill without recursing.
const INLINE_FRAMES: usize = 16;

/// Explicit stack of open containers for the DOM walker.
struct FrameStack<'v> {
    inline: [MaybeUninit<Frame<'v>>; INLINE_FRAMES],
    inline_len: usize,
    spill: Vec<Frame<'v>>,
}

impl<'v> FrameStack<'v> {
    fn new() -> Self {
        Self {
            inline: [const { MaybeUninit::uninit() }; INLINE_FRAMES],
            inline_len: 0,
            spill: Vec::new(),
        }
    }

    #[inline(always)]
    fn push(&mut self, frame: Frame<'v>) {
        if self.inline_len < INLINE_FRAMES {
            // SAFETY: the branch proves the slot index is in bounds.
            unsafe {
                self.inline.get_unchecked_mut(self.inline_len).write(frame);
            }
            self.inline_len += 1;
        } else {
            self.spill.push(frame);
        }
    }

    #[inline(always)]
    fn pop(&mut self) -> Option<Frame<'v>> {
        // Spill entries sit above the inline slots; only a full inline array
        // can have a spill entry to pop.
        if self.inline_len == INLINE_FRAMES
            && let Some(frame) = self.spill.pop()
        {
            return Some(frame);
        }
        if self.inline_len == 0 {
            return None;
        }
        self.inline_len -= 1;
        // SAFETY: slots below `inline_len` hold initialized frames; this slot
        // is moved out and never read again.
        Some(unsafe {
            self.inline
                .get_unchecked(self.inline_len)
                .assume_init_read()
        })
    }
}

/// Growable output buffer. Growth is amortized through `Vec` doubling; the
/// writer never shrinks or reallocates per token.
///
/// The DOM walkers use an explicit heap stack for container nesting, so
/// parser-valid [`crate::MAX_DEPTH`] values serialize within a small thread
/// stack and hand-built values of any depth serialize too. The serde
/// serializer still recurses through the serde protocol.
pub(crate) struct Writer<W: Sink = VecSink, const PRETTY: bool = false> {
    pub(crate) out: W,
    indent: usize,
}

impl<W: Sink, const PRETTY: bool> Writer<W, PRETTY> {
    pub(crate) fn new(out: W) -> Self {
        Self { out, indent: 0 }
    }

    /// Write a signed integer value.
    #[cfg(feature = "python")]
    #[inline(always)]
    pub(crate) fn write_i64(&mut self, value: i64) {
        self.out.extend_i64(value);
    }

    /// Write an unsigned integer value.
    #[cfg(feature = "python")]
    #[inline(always)]
    pub(crate) fn write_u64(&mut self, value: u64) {
        self.out.extend_u64(value);
    }

    /// Append raw JSON bytes already validated by the caller.
    #[cfg(feature = "python")]
    #[inline(always)]
    pub(crate) fn write_raw(&mut self, bytes: &[u8]) {
        self.out.extend(bytes);
    }

    /// Append a single raw byte.
    #[cfg(feature = "python")]
    #[inline(always)]
    pub(crate) fn write_byte(&mut self, byte: u8) {
        self.out.push(byte);
    }

    /// Write a non-empty object's members, returning the child frame that must
    /// be descended into, or `None` once the object is closed.
    #[inline(always)]
    fn write_object<'v, I: ObjectIter<'v>>(
        &mut self,
        mut iter: I,
        mut first: bool,
        stack: &mut FrameStack<'v>,
    ) -> Option<Frame<'v>> {
        if PRETTY {
            while let Some((key, item)) = iter.next_entry() {
                let at_first = first;
                first = false;
                self.before_item(at_first);
                self.write_escaped(key.as_str());
                self.write_key_value_separator();
                if let Some(child) = self.write_pretty_value(item) {
                    stack.push(iter.into_frame());
                    return Some(child);
                }
            }
            self.after_items(false, b'}');
            None
        } else {
            if first {
                let (key, item) = iter.next_entry().expect("frame holds an entry");
                if self.out.write_key(key.as_str().as_bytes()) {
                    if let Some(child) = self.write_compact_after_key(item) {
                        stack.push(iter.into_frame());
                        return Some(child);
                    }
                } else {
                    self.write_escaped(key.as_str());
                    self.out.push(b':');
                    if let Some(child) = self.write_compact_plain(item) {
                        stack.push(iter.into_frame());
                        return Some(child);
                    }
                }
            }
            while let Some((key, item)) = iter.next_entry() {
                if self.out.write_key_separated(b',', key.as_str().as_bytes()) {
                    if let Some(child) = self.write_compact_after_key(item) {
                        stack.push(iter.into_frame());
                        return Some(child);
                    }
                } else {
                    self.out.push(b',');
                    self.write_escaped(key.as_str());
                    self.out.push(b':');
                    if let Some(child) = self.write_compact_plain(item) {
                        stack.push(iter.into_frame());
                        return Some(child);
                    }
                }
            }
            self.out.push(b'}');
            None
        }
    }

    /// Serialize `value`, keeping open containers on an explicit stack.
    ///
    /// The active container lives in a local frame; only nested containers are
    /// pushed, so a scalar run stays in a tight inner loop and resuming a
    /// parent costs one pop. Parser-valid nesting uses inline stack slots
    /// instead of call-stack frames.
    pub(super) fn write_value<'v>(&mut self, value: &'v Value<'v>) {
        let root = if PRETTY {
            self.write_pretty_value(value)
        } else {
            self.write_compact_plain(value)
        };
        let Some(mut frame) = root else {
            return;
        };
        let mut stack = FrameStack::new();
        let mut first = true;
        'frames: loop {
            match frame {
                Frame::ObjectSmall { iter } => {
                    if let Some(child) = self.write_object(iter, first, &mut stack) {
                        first = true;
                        frame = child;
                        continue 'frames;
                    }
                },
                Frame::Array { mut items } => {
                    if PRETTY {
                        while let Some((item, rest)) = items.split_first() {
                            items = rest;
                            let at_first = first;
                            first = false;
                            self.before_item(at_first);
                            if let Some(child) = self.write_pretty_value(item) {
                                stack.push(Frame::Array { items });
                                first = true;
                                frame = child;
                                continue 'frames;
                            }
                        }
                        self.after_items(false, b']');
                    } else {
                        if first {
                            let (item, rest) = items.split_first().expect("frame holds an item");
                            items = rest;
                            if let Some(child) = self.write_compact_plain(item) {
                                stack.push(Frame::Array { items });
                                first = true;
                                frame = child;
                                continue 'frames;
                            }
                        }
                        let mut closed = false;
                        while let Some((item, rest)) = items.split_first() {
                            items = rest;
                            if let Value::F64(n) = item
                                && items.is_empty()
                            {
                                self.write_f64_separated_closed(*n, b',', b']');
                                closed = true;
                                break;
                            }
                            if let Some(child) = self.write_compact_comma(item) {
                                stack.push(Frame::Array { items });
                                first = true;
                                frame = child;
                                continue 'frames;
                            }
                        }
                        if !closed {
                            self.out.push(b']');
                        }
                    }
                },
                Frame::ObjectLarge { iter } => {
                    if let Some(child) = self.write_object(iter, first, &mut stack) {
                        first = true;
                        frame = child;
                        continue 'frames;
                    }
                },
            }
            first = false;
            match stack.pop() {
                Some(parent) => frame = parent,
                None => break,
            }
        }
    }

    /// Build the object frame for a non-empty map, selecting the concrete
    /// small or large cursor without branching per entry later.
    #[inline(always)]
    fn object_frame<'v>(members: &'v Map<'v>) -> Option<Frame<'v>> {
        match members.repr() {
            MapRepr::Small(entries) if !entries.is_empty() => Some(Frame::ObjectSmall {
                iter: entries.iter(),
            }),
            MapRepr::Large(map) if !map.is_empty() => Some(Frame::ObjectLarge { iter: map.iter() }),
            MapRepr::Small(_) | MapRepr::Large(_) => None,
        }
    }

    /// Write a pretty value, returning a frame for a non-empty container.
    #[inline(always)]
    fn write_pretty_value<'v>(&mut self, value: &'v Value<'v>) -> Option<Frame<'v>> {
        match value {
            Value::Null => {
                self.out.extend(b"null");
                None
            },
            Value::Bool(true) => {
                self.out.extend(b"true");
                None
            },
            Value::Bool(false) => {
                self.out.extend(b"false");
                None
            },
            Value::I64(n) => {
                self.out.extend_i64(*n);
                None
            },
            Value::U64(n) => {
                self.out.extend_u64(*n);
                None
            },
            Value::F64(n) => {
                self.write_f64(*n);
                None
            },
            Value::Str(s) => {
                self.write_escaped(s.as_str());
                None
            },
            Value::Array(items) => {
                self.out.push(b'[');
                if items.is_empty() {
                    self.out.push(b']');
                    None
                } else {
                    Some(Frame::Array {
                        items: items.as_slice(),
                    })
                }
            },
            Value::Object(members) => {
                self.out.push(b'{');
                let frame = Self::object_frame(members);
                if frame.is_none() {
                    self.out.push(b'}');
                }
                frame
            },
        }
    }

    /// Write a compact value with no leading separator, returning a frame for
    /// a non-empty container.
    #[inline(always)]
    fn write_compact_plain<'v>(&mut self, value: &'v Value<'v>) -> Option<Frame<'v>> {
        // The object tag check folds to one branch and keeps the remaining
        // scalar dispatch table smaller.
        if let Value::Object(members) = value {
            self.out.push(b'{');
            let frame = Self::object_frame(members);
            if frame.is_none() {
                self.out.push(b'}');
            }
            return frame;
        }
        match value {
            Value::Array(items) => {
                self.out.push(b'[');
                if items.is_empty() {
                    self.out.push(b']');
                    None
                } else {
                    Some(Frame::Array {
                        items: items.as_slice(),
                    })
                }
            },
            Value::Null => {
                self.out.extend(b"null");
                None
            },
            Value::Bool(true) => {
                self.out.extend(b"true");
                None
            },
            Value::Bool(false) => {
                self.out.extend(b"false");
                None
            },
            Value::I64(n) => {
                self.out.extend_i64(*n);
                None
            },
            Value::U64(n) => {
                self.out.extend_u64(*n);
                None
            },
            Value::F64(n) => {
                self.write_f64_dom(*n);
                None
            },
            Value::Str(s) => {
                self.write_escaped(s.as_str());
                None
            },
            Value::Object(_) => unreachable!(),
        }
    }

    /// Write a compact array item after a comma, fusing the separator into
    /// the scalar or opener write. Two-float arrays take the pair path.
    #[inline(always)]
    fn write_compact_comma<'v>(&mut self, value: &'v Value<'v>) -> Option<Frame<'v>> {
        if let Value::Object(members) = value {
            self.out.push_separated(b',', b'{');
            let frame = Self::object_frame(members);
            if frame.is_none() {
                self.out.push(b'}');
            }
            return frame;
        }
        match value {
            Value::Array(items) => {
                if let [Value::F64(a), Value::F64(b)] = items.as_slice() {
                    self.write_f64_pair_separated(*a, *b);
                    None
                } else {
                    self.out.push_separated(b',', b'[');
                    if items.is_empty() {
                        self.out.push(b']');
                        None
                    } else {
                        Some(Frame::Array {
                            items: items.as_slice(),
                        })
                    }
                }
            },
            Value::Null => {
                self.out.extend_separated(b',', b"null");
                None
            },
            Value::Bool(true) => {
                self.out.extend_separated(b',', b"true");
                None
            },
            Value::Bool(false) => {
                self.out.extend_separated(b',', b"false");
                None
            },
            Value::I64(n) => {
                self.out.extend_i64_separated(b',', *n);
                None
            },
            Value::U64(n) => {
                self.out.extend_u64_separated(b',', *n);
                None
            },
            Value::F64(n) => {
                self.write_f64_dom_separated(*n, b',');
                None
            },
            Value::Str(s) => {
                self.write_escaped_separated(s.as_str(), b',');
                None
            },
            Value::Object(_) => unreachable!(),
        }
    }

    /// Write a compact object value right after its key write: container
    /// openers and short literals go into the slack the key reserved for the
    /// `:` separator.
    #[inline(always)]
    fn write_compact_after_key<'v>(&mut self, value: &'v Value<'v>) -> Option<Frame<'v>> {
        if let Value::Object(members) = value {
            self.out.push_after_key(b'{');
            let frame = Self::object_frame(members);
            if frame.is_none() {
                self.out.push(b'}');
            }
            return frame;
        }
        match value {
            Value::Array(items) => {
                if items.is_empty() {
                    self.out.extend_after_key(b"[]");
                    None
                } else {
                    self.out.push_after_key(b'[');
                    Some(Frame::Array {
                        items: items.as_slice(),
                    })
                }
            },
            Value::Null => {
                self.out.extend_after_key(b"null");
                None
            },
            Value::Bool(true) => {
                self.out.extend_after_key(b"true");
                None
            },
            Value::Bool(false) => {
                self.out.extend_after_key(b"false");
                None
            },
            Value::I64(n) => {
                self.out.extend_i64_after_key(*n);
                None
            },
            Value::U64(n) => {
                self.out.extend_u64_after_key(*n);
                None
            },
            Value::F64(n) => {
                self.write_f64_dom_after_key(*n);
                None
            },
            Value::Str(s) => {
                self.write_escaped_after_key(s.as_str());
                None
            },
            Value::Object(_) => unreachable!(),
        }
    }

    /// Emit the separator before a container item. The first item opens the
    /// indent level (pretty mode); later items get a comma. Shared by the DOM
    /// writer and the serde serializer so both produce identical bytes.
    /// Callers track firstness themselves (`first` is true until the first
    /// item is written).
    pub(crate) fn before_item(&mut self, first: bool) {
        if PRETTY {
            if first {
                self.indent += 1;
            } else {
                self.out.push(b',');
            }
            self.newline_indent();
        } else if !first {
            self.out.push(b',');
        }
    }

    /// Close a container after its items. Empty containers close inline
    /// (pretty mode emits no newline inside them).
    pub(crate) fn after_items(&mut self, first: bool, close: u8) {
        if PRETTY && !first {
            self.indent -= 1;
            self.newline_indent();
        }
        self.out.push(close);
    }

    /// `:` after a key, followed by a space in pretty mode.
    pub(crate) fn write_key_value_separator(&mut self) {
        self.out.push(b':');
        if PRETTY {
            self.out.push(b' ');
        }
    }

    /// Write an object key and the separator that follows it, in one reserved
    /// write on the compact path.
    #[cfg(feature = "serde")]
    #[inline(always)]
    pub(crate) fn write_key_with_separator(&mut self, key: &str) {
        if !PRETTY && self.out.write_key(key.as_bytes()) {
            return;
        }
        self.write_escaped(key);
        self.write_key_value_separator();
    }

    /// Write an opening container byte followed by an object key and its
    /// separator, fusing both into one reserved write on the compact path.
    #[cfg(feature = "serde")]
    #[inline(always)]
    pub(crate) fn write_key_opened_with_separator(&mut self, open: u8, key: &str) {
        if !PRETTY && self.out.write_key_opened(open, key.as_bytes()) {
            return;
        }
        self.out.push(open);
        self.write_key_with_separator(key);
    }

    /// Write `sep` and an opening container byte followed by an object key
    /// and its separator, fusing all three into one reserved write on the
    /// compact path.
    #[cfg(feature = "serde")]
    #[inline(always)]
    pub(crate) fn write_key_opens_with_separator(&mut self, sep: u8, open: u8, key: &str) {
        if !PRETTY && self.out.write_key_opens(sep, open, key.as_bytes()) {
            return;
        }
        self.out.push(sep);
        self.out.push(open);
        self.write_key_with_separator(key);
    }

    /// Write `sep` followed by an object key and its separator, fusing the
    /// prefix into one reserved write on the compact path.
    #[cfg(feature = "serde")]
    #[inline(always)]
    pub(crate) fn write_key_separated_with_separator(&mut self, sep: u8, key: &str) {
        if !PRETTY && self.out.write_key_separated(sep, key.as_bytes()) {
            return;
        }
        self.out.push(sep);
        self.write_key_with_separator(key);
    }

    /// Open an externally tagged variant wrapper: `{"name":` in compact mode,
    /// `{\n<indent>"name": ` in pretty mode. Closed by [`Self::end_variant`].
    // Only the serde Serializer reaches these; the DOM path never emits
    // variants.
    #[cfg(feature = "serde")]
    pub(crate) fn begin_variant(&mut self, name: &str) {
        self.out.push(b'{');
        if PRETTY {
            self.indent += 1;
            self.newline_indent();
        }
        self.write_key_with_separator(name);
    }

    /// Close the wrapper opened by [`Self::begin_variant`].
    #[cfg(feature = "serde")]
    pub(crate) fn end_variant(&mut self) {
        if PRETTY {
            self.indent -= 1;
            self.newline_indent();
        }
        self.out.push(b'}');
    }

    /// Newline plus two spaces per indent level. Only called from the pretty
    /// instantiation.
    fn newline_indent(&mut self) {
        self.out.push(b'\n');
        let width = 2 * self.indent;
        let cached = width.min(SPACE_CACHE.len());
        self.out.extend(&SPACE_CACHE[..cached]);
        for _ in 0..width - cached {
            self.out.push(b' ');
        }
    }

    /// Non-finite floats emit `null`; zmij only sees finite values because it
    /// would emit `NaN`/`inf` otherwise.
    #[inline(always)]
    pub(crate) fn write_f64(&mut self, n: f64) {
        if finite_f64(n) {
            let mut buffer = zmij::Buffer::new();
            self.out.extend_float(buffer.format_finite(n).as_bytes());
        } else {
            self.write_nonfinite();
        }
    }

    /// [`Self::write_f64`] for an object value following its key.
    #[cfg(feature = "serde")]
    #[inline(always)]
    pub(crate) fn write_f64_after_key(&mut self, n: f64) {
        if finite_f64(n) {
            let mut buffer = zmij::Buffer::new();
            self.out
                .extend_float_after_key(buffer.format_finite(n).as_bytes());
        } else {
            self.out.extend_after_key(b"null");
        }
    }

    /// [`Self::write_f64`] with a separator byte written together with the number.
    #[cfg(feature = "serde")]
    #[inline(always)]
    pub(crate) fn write_f64_separated(&mut self, n: f64, sep: u8) {
        if finite_f64(n) {
            let mut buffer = zmij::Buffer::new();
            self.out
                .extend_separated(sep, buffer.format_finite(n).as_bytes());
        } else {
            self.write_nonfinite_separated(sep);
        }
    }

    /// DOM compact float writer that goes through the sink's float cache.
    #[inline(always)]
    fn write_f64_dom(&mut self, n: f64) {
        if finite_f64(n) {
            self.out.extend_f64_dom(n, 0, 0);
        } else {
            self.write_nonfinite();
        }
    }

    /// DOM compact float writer for an object value following its key.
    #[inline(always)]
    fn write_f64_dom_after_key(&mut self, n: f64) {
        if finite_f64(n) {
            self.out.extend_f64_dom_after_key(n);
        } else {
            self.write_nonfinite();
        }
    }

    /// DOM compact float writer with a comma separator.
    #[inline(always)]
    fn write_f64_dom_separated(&mut self, n: f64, sep: u8) {
        if finite_f64(n) {
            self.out.extend_f64_dom(n, sep, 0);
        } else {
            self.write_nonfinite_separated(sep);
        }
    }

    /// [`Self::write_f64_separated`] with a closing bracket after the number.
    #[inline(always)]
    fn write_f64_separated_closed(&mut self, n: f64, sep: u8, close: u8) {
        if finite_f64(n) {
            self.out.extend_f64_dom(n, sep, close);
        } else {
            self.write_nonfinite_separated(sep);
            self.out.push(close);
        }
    }

    /// [`Self::write_f64`] with `sep` and an opening bracket in front of the number.
    #[inline(always)]
    fn write_f64_separated_opened(&mut self, n: f64, sep: u8, open: u8) {
        if finite_f64(n) {
            let mut buffer = zmij::Buffer::new();
            self.out
                .extend_separated_opened(sep, open, buffer.format_finite(n).as_bytes());
        } else {
            self.out.push(sep);
            self.out.push(open);
            self.write_nonfinite();
        }
    }

    /// Write a two-float array body as `,open,a,sep,b]` in one reserved
    /// write. Non-finite values fall back to the individual writers.
    #[inline(always)]
    fn write_f64_pair_separated(&mut self, a: f64, b: f64) {
        if finite_f64_pair(a, b) {
            let mut buffer_a = zmij::Buffer::new();
            let first = buffer_a.format_finite(a).as_bytes();
            let mut buffer_b = zmij::Buffer::new();
            let second = buffer_b.format_finite(b).as_bytes();
            self.out
                .extend_separated_pair(b',', b'[', first, b',', second, b']');
        } else {
            self.write_f64_pair_nonfinite(a, b);
        }
    }

    /// Cold fallback for a two-float array with a non-finite lane.
    #[cold]
    #[inline(never)]
    fn write_f64_pair_nonfinite(&mut self, a: f64, b: f64) {
        self.write_f64_separated_opened(a, b',', b'[');
        self.write_f64_separated_closed(b, b',', b']');
    }

    /// Strict JSON spells non-finite floats as `null`; kept out of the finite
    /// float path.
    #[cold]
    #[inline(never)]
    fn write_nonfinite(&mut self) {
        self.out.extend(b"null");
    }

    #[cold]
    #[inline(never)]
    fn write_nonfinite_separated(&mut self, sep: u8) {
        self.out.extend_separated(sep, b"null");
    }

    /// Finite f32 values take zmij's f32 path: widening to f64 first would
    /// print the shortest f64 representation of the widened value (`0.1f32`
    /// as `0.10000000149011612`) instead of the shortest f32 one (`0.1`),
    /// diverging from serde_json. Non-finite values emit `null`.
    #[cfg(feature = "serde")]
    #[inline]
    pub(crate) fn write_f32(&mut self, n: f32) {
        if n.abs() <= f32::MAX {
            let mut buffer = zmij::Buffer::new();
            self.out.extend(buffer.format_finite(n).as_bytes());
        } else {
            self.write_nonfinite();
        }
    }

    /// [`Self::write_f32`] for an object value following its key.
    #[cfg(feature = "serde")]
    #[inline]
    pub(crate) fn write_f32_after_key(&mut self, n: f32) {
        if n.abs() <= f32::MAX {
            let mut buffer = zmij::Buffer::new();
            self.out
                .extend_float_after_key(buffer.format_finite(n).as_bytes());
        } else {
            self.out.extend_after_key(b"null");
        }
    }

    /// [`Self::write_escaped`] for an object value following its key, using the
    /// slack the key write reserved when the string fits.
    #[inline(always)]
    pub(crate) fn write_escaped_after_key(&mut self, s: &str) {
        let bytes = s.as_bytes();
        if self.out.write_string_after_key(bytes) {
            return;
        }
        self.write_escaped(s);
    }

    #[inline(always)]
    pub(crate) fn write_escaped(&mut self, s: &str) {
        let bytes = s.as_bytes();
        if self.out.write_string(bytes) {
            return;
        }
        // Streaming sinks keep a fixed-size buffer and append through the
        // checked push/extend path.
        if !needs_escape(bytes) {
            self.out.push(b'"');
            self.out.extend(bytes);
            self.out.push(b'"');
            return;
        }
        write_escaped_append(&mut self.out, bytes);
    }

    /// [`Self::write_escaped`] with a leading separator written in the same reserved
    /// write as the opening quote. `sep` must be nonzero.
    #[inline(always)]
    pub(crate) fn write_escaped_separated(&mut self, s: &str, sep: u8) {
        if self.out.write_string_separated(sep, s.as_bytes()) {
            return;
        }
        self.out.push(sep);
        self.write_escaped(s);
    }

    /// [`Self::write_escaped`] with an optional leading separator (`0` means none).
    #[cfg(feature = "serde")]
    #[inline(always)]
    pub(crate) fn write_escaped_prefixed(&mut self, s: &str, sep: u8) {
        if sep == 0 {
            self.write_escaped(s);
        } else {
            self.write_escaped_separated(s, sep);
        }
    }
}

/// Finite test for the float writers: `abs(n) <= MAX` holds for finite values
/// only, since NaN fails the comparison and both infinities exceed the bound.
#[inline(always)]
fn finite_f64(n: f64) -> bool {
    n.abs() <= f64::MAX
}

/// Finite test for both lanes of an f64 pair, sharing one packed SSE2
/// compare on x86_64. NaN and both infinities fail the comparison.
#[inline(always)]
fn finite_f64_pair(a: f64, b: f64) -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        use core::arch::x86_64::{
            _mm_and_pd, _mm_cmple_pd, _mm_movemask_pd, _mm_set_pd, _mm_set1_pd,
        };
        // SAFETY: SSE2 is part of the x86_64 baseline.
        unsafe {
            let pair = _mm_set_pd(b, a);
            let abs = _mm_and_pd(pair, _mm_set1_pd(f64::from_bits(0x7fff_ffff_ffff_ffff)));
            let finite = _mm_cmple_pd(abs, _mm_set1_pd(f64::MAX));
            _mm_movemask_pd(finite) == 3
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        finite_f64(a) && finite_f64(b)
    }
}
