//! Direct JSON to Python object builder over the stage-1 structural index.
//!
//! Container members are collected in reusable stack arenas and materialized
//! once their closing bracket is reached: lists get an exact-size allocation
//! and dicts get `_PyDict_NewPresized` plus repeated object keys that reuse a
//! per-parse intern cache. Clean strings are handed to CPython without an
//! intermediate Rust string; escaped strings decode through the shared string
//! scanner.

use core::ffi::c_char;

use super::{
    Fail, PResult, ffi,
    ffi::{
        _Py_DecRef, _Py_IncRef, _PyDict_NewPresized, PyDict_New, PyDict_SetItem,
        PyFloat_FromDouble, PyList_New, PyLong_FromLongLong, PyLong_FromUnsignedLongLong, PyObject,
        PyRef, PyUnicode_FromStringAndSize,
    },
    raise_crate_error, raise_value_error,
};
use crate::{
    Error, ErrorKind, MAX_DEPTH,
    parser::{
        Stage1Buffers, simd,
        stage2::{
            strings::{SpanCursor, parse_string_spanned},
            tokens::{is_token_entry, parse_token_at_byte},
        },
    },
    value::{Str, Value},
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Ctx {
    Root,
    ArrayFirst,
    ArrayValue,
    ObjectValue,
}

struct KeyEntry<'a> {
    hash: u64,
    bytes: &'a [u8],
    obj: *mut PyObject,
}

/// Per-parse cache of decoded object keys. Entries own one strong reference
/// each, released when the cache drops.
struct KeyCache<'a> {
    entries: Vec<KeyEntry<'a>>,
    table: Vec<u32>,
}

impl<'a> KeyCache<'a> {
    fn new() -> Self {
        Self {
            entries: Vec::new(),
            table: Vec::new(),
        }
    }

    fn grow(&mut self) {
        let cap = if self.table.is_empty() {
            64
        } else {
            self.table.len() * 2
        };
        let mut table = vec![0u32; cap];
        let mask = cap - 1;
        for (i, entry) in self.entries.iter().enumerate() {
            let mut slot = slot_of(entry.hash, mask);
            while table[slot] != 0 {
                slot = (slot + 1) & mask;
            }
            table[slot] = u32::try_from(i + 1).expect("key cache fits u32");
        }
        self.table = table;
    }

    fn intern(&mut self, s: &'a str) -> PResult<PyRef> {
        let bytes = s.as_bytes();
        let hash = hash_bytes(bytes);
        if !self.table.is_empty() {
            let mask = self.table.len() - 1;
            let mut slot = slot_of(hash, mask);
            loop {
                let idx = self.table[slot];
                if idx == 0 {
                    break;
                }
                let entry = &self.entries[usize::try_from(idx - 1).expect("slot index fits usize")];
                if entry.hash == hash && entry.bytes == bytes {
                    return Ok(unsafe { PyRef::from_borrowed(entry.obj) });
                }
                slot = (slot + 1) & mask;
            }
        }
        if self.table.is_empty() || self.entries.len() * 2 >= self.table.len() {
            self.grow();
        }
        let new_obj = unsafe {
            PyUnicode_FromStringAndSize(bytes.as_ptr().cast::<c_char>(), bytes.len().cast_signed())
        };
        let obj = unsafe { PyRef::from_new(new_obj) }.map_err(|()| Fail)?;
        let ptr = obj.as_ptr();
        unsafe { _Py_IncRef(ptr) };
        let idx = self.entries.len() + 1;
        let idx_u32 = u32::try_from(idx).expect("key cache fits u32");
        self.entries.push(KeyEntry {
            hash,
            bytes,
            obj: ptr,
        });
        let mask = self.table.len() - 1;
        let mut slot = slot_of(hash, mask);
        while self.table[slot] != 0 {
            slot = (slot + 1) & mask;
        }
        self.table[slot] = idx_u32;
        Ok(obj)
    }
}

impl Drop for KeyCache<'_> {
    fn drop(&mut self) {
        for entry in &self.entries {
            unsafe { _Py_DecRef(entry.obj) };
        }
    }
}

#[allow(clippy::cast_possible_truncation)] // low hash bits keep their mix
#[inline]
fn slot_of(hash: u64, mask: usize) -> usize {
    (hash as usize) & mask
}

#[inline]
fn hash_bytes(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64 ^ (bytes.len() as u64);
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Extent of a strict JSON integer literal starting at `off`. Returns `None`
/// for fractions, exponents, invalid leading zeros, or tokens followed by
/// non-delimiter bytes.
#[cold]
fn scan_json_integer(bytes: &[u8], off: usize) -> Option<usize> {
    let mut i = off;
    if bytes.get(i) == Some(&b'-') {
        i += 1;
    }
    match *bytes.get(i)? {
        b'0' => {
            i += 1;
            if bytes.get(i).is_some_and(u8::is_ascii_digit) {
                return None;
            }
        },
        b'1'..=b'9' => {
            i += 1;
            while bytes.get(i).is_some_and(u8::is_ascii_digit) {
                i += 1;
            }
        },
        _ => return None,
    }
    if let Some(&next) = bytes.get(i) {
        let delimiter = matches!(
            next,
            b' ' | b'\t' | b'\n' | b'\r' | b',' | b']' | b'}' | b':' | b'[' | b'{' | b'"'
        );
        if !delimiter {
            return None;
        }
    }
    Some(i)
}

/// Exact Python integer for an integer literal wider than `i64`/`u64`.
#[cold]
fn big_int(literal: &[u8]) -> PResult<PyRef> {
    let c = std::ffi::CString::new(literal).unwrap_or_default();
    let ptr = unsafe { ffi::PyLong_FromString(c.as_ptr(), core::ptr::null_mut(), 10) };
    unsafe { PyRef::from_new(ptr) }.map_err(|()| Fail)
}

struct Builder<'b, 's> {
    bytes: &'b [u8],
    index: &'b [u32],
    pos: usize,
    clean: SpanCursor<'s>,
    dirty: SpanCursor<'s>,
    keys: KeyCache<'b>,
    /// Raw owned references of the array currently being built.
    arr: Vec<*mut PyObject>,
    /// Raw owned key/value references of the object currently being built.
    pairs: Vec<(*mut PyObject, *mut PyObject)>,
}

impl<'b> Builder<'b, '_> {
    #[cold]
    #[allow(clippy::needless_pass_by_value)] // callers pass temporary located errors
    fn fail(err: Error) -> Fail {
        raise_crate_error(&err);
        Fail
    }

    #[cold]
    fn eof(&self) -> Fail {
        Self::fail(Error::at(
            ErrorKind::UnexpectedEof,
            self.bytes,
            self.bytes.len(),
        ))
    }

    #[cold]
    fn syntax(&self, message: &str, off: usize) -> Fail {
        Self::fail(Error::syntax(message, self.bytes, off))
    }

    #[inline]
    fn next_entry(&mut self) -> Option<(usize, u8)> {
        let entry = *self.index.get(self.pos)?;
        self.pos += 1;
        let off = entry as usize;
        let byte = unsafe { *self.bytes.get_unchecked(off) };
        Some((off, byte))
    }

    #[inline]
    fn peek_byte(&self) -> Option<u8> {
        let entry = *self.index.get(self.pos)?;
        let off = entry as usize;
        Some(unsafe { *self.bytes.get_unchecked(off) })
    }

    #[inline]
    fn peek_entry(&self) -> Option<(usize, u8)> {
        let entry = *self.index.get(self.pos)?;
        let off = entry as usize;
        Some((off, unsafe { *self.bytes.get_unchecked(off) }))
    }

    /// Parse a scalar array element or object value without the generic
    /// value dispatch when the next index entry is a string or bare token.
    #[inline]
    fn parse_inline_scalar(&mut self) -> Option<PResult<PyRef>> {
        let (off, byte) = self.peek_entry()?;
        if byte == b'"' || is_token_entry(byte) {
            self.pos += 1;
            Some(if byte == b'"' {
                self.parse_string_ref(off)
            } else {
                self.parse_token(off, byte)
            })
        } else {
            None
        }
    }

    /// Pre-scan a complete flat scalar array starting at the current entry.
    /// Returns the element count and the index position after its `]`.
    fn scan_flat_scalar_array(&self) -> Option<(usize, usize)> {
        let mut pos = self.pos;
        let mut count = 0usize;
        loop {
            let entry = *self.index.get(pos)?;
            let byte = unsafe { *self.bytes.get_unchecked(entry as usize) };
            if byte != b'"' && !is_token_entry(byte) {
                return None;
            }
            count += 1;
            pos += 1;
            let sep = *self.index.get(pos)?;
            match unsafe { *self.bytes.get_unchecked(sep as usize) } {
                b']' => return Some((count, pos + 1)),
                b',' => pos += 1,
                _ => return None,
            }
        }
    }

    fn parse_root(&mut self) -> PResult<PyRef> {
        if self.index.is_empty() {
            return Err(self.eof());
        }
        let root = self.parse_value(Ctx::Root, 0)?;
        if self.pos != self.index.len() {
            let off = self.index[self.pos] as usize;
            return Err(Self::fail(Error::at(
                ErrorKind::TrailingCharacters,
                self.bytes,
                off,
            )));
        }
        Ok(root)
    }

    fn parse_value(&mut self, ctx: Ctx, depth: usize) -> PResult<PyRef> {
        let Some((off, byte)) = self.next_entry() else {
            return Err(self.eof());
        };
        match byte {
            b'"' => self.parse_string_ref(off),
            b'[' => self.parse_array(off, depth),
            b'{' => self.parse_object(off, depth),
            b']' | b'}' | b',' | b':' => {
                let message = match (ctx, byte) {
                    (Ctx::Root, b']') => "unexpected ']'",
                    (Ctx::Root | Ctx::ArrayFirst, b'}') => "unexpected '}'",
                    (Ctx::Root | Ctx::ArrayFirst, b',') => "unexpected ','",
                    (Ctx::Root | Ctx::ArrayFirst | Ctx::ArrayValue, b':') => "unexpected ':'",
                    _ => "expected value",
                };
                Err(self.syntax(message, off))
            },
            _ => self.parse_token(off, byte),
        }
    }

    #[inline]
    fn parse_string_ref(&mut self, off: usize) -> PResult<PyRef> {
        let s = parse_string_spanned(self.bytes, off, &mut self.clean, &mut self.dirty)
            .map_err(Self::fail)?;
        let py_str = unsafe {
            PyUnicode_FromStringAndSize(
                s.as_str().as_ptr().cast::<c_char>(),
                s.as_str().len().cast_signed(),
            )
        };
        unsafe { PyRef::from_new(py_str) }.map_err(|()| Fail)
    }

    #[inline]
    fn key_ref(&mut self, key: Str<'b>) -> PResult<PyRef> {
        match key {
            Str::Static(s) => self.keys.intern(s),
            Str::Dynamic(s) => {
                let ptr = unsafe {
                    PyUnicode_FromStringAndSize(s.as_ptr().cast::<c_char>(), s.len().cast_signed())
                };
                unsafe { PyRef::from_new(ptr) }.map_err(|()| Fail)
            },
        }
    }

    #[inline]
    fn parse_token(&mut self, off: usize, byte: u8) -> PResult<PyRef> {
        let value = match parse_token_at_byte(self.bytes, off, byte) {
            Ok(value) => value,
            Err(err) => {
                if matches!(err.kind(), ErrorKind::InvalidNumber)
                    && let Some(end) = scan_json_integer(self.bytes, off)
                {
                    return big_int(&self.bytes[off..end]);
                }
                return Err(Self::fail(err));
            },
        };
        let ptr = unsafe {
            match value {
                Value::Null => {
                    let p = ffi::none_ptr();
                    _Py_IncRef(p);
                    p
                },
                Value::Bool(true) => {
                    let p = ffi::true_ptr();
                    _Py_IncRef(p);
                    p
                },
                Value::Bool(false) => {
                    let p = ffi::false_ptr();
                    _Py_IncRef(p);
                    p
                },
                Value::U64(n) => PyLong_FromUnsignedLongLong(n),
                Value::I64(n) => PyLong_FromLongLong(n),
                Value::F64(n) => {
                    if let Some(end) = scan_json_integer(self.bytes, off) {
                        return big_int(&self.bytes[off..end]);
                    }
                    PyFloat_FromDouble(n)
                },
                _ => unreachable!("token parser returns scalar values only"),
            }
        };
        unsafe { PyRef::from_new(ptr) }.map_err(|()| Fail)
    }

    fn cleanup_arr(&mut self, mark: usize) {
        for &ptr in &self.arr[mark..] {
            unsafe { _Py_DecRef(ptr) };
        }
        self.arr.truncate(mark);
    }

    fn cleanup_pairs(&mut self, mark: usize) {
        for &(key, value) in &self.pairs[mark..] {
            unsafe {
                _Py_DecRef(key);
                _Py_DecRef(value);
            }
        }
        self.pairs.truncate(mark);
    }

    fn parse_array(&mut self, open_off: usize, depth: usize) -> PResult<PyRef> {
        if depth >= MAX_DEPTH {
            return Err(Self::fail(Error::at(
                ErrorKind::DepthLimitExceeded,
                self.bytes,
                open_off,
            )));
        }
        if self.peek_byte() == Some(b']') {
            self.pos += 1;
            let list = unsafe { PyList_New(0) };
            return unsafe { PyRef::from_new(list) }.map_err(|()| Fail);
        }
        if let Some((count, end_pos)) = self.scan_flat_scalar_array() {
            let list = unsafe { PyList_New(count.cast_signed()) };
            let list = unsafe { PyRef::from_new(list) }.map_err(|()| Fail)?;
            for i in 0..count {
                let (off, byte) = self.next_entry().expect("prescanned element");
                let item = if byte == b'"' {
                    self.parse_string_ref(off)?
                } else {
                    self.parse_token(off, byte)?
                };
                let ptr = item.into_raw();
                // SAFETY: `i < count` matches the list size; the call steals
                // `ptr`. Any earlier error drops the list with NULL slots,
                // which CPython's list deallocator handles.
                unsafe { ffi::list_set_item(list.as_ptr(), i.cast_signed(), ptr) };
                self.pos += 1;
            }
            debug_assert_eq!(self.pos, end_pos);
            return Ok(list);
        }
        let mark = self.arr.len();
        let child_depth = depth + 1;
        let mut ctx = Ctx::ArrayFirst;
        loop {
            let item = if let Some(result) = self.parse_inline_scalar() {
                result
            } else {
                self.parse_value(ctx, child_depth)
            };
            let item = match item {
                Ok(item) => item,
                Err(fail) => {
                    self.cleanup_arr(mark);
                    return Err(fail);
                },
            };
            self.arr.push(item.into_raw());
            let Some((sep_off, sep_byte)) = self.next_entry() else {
                self.cleanup_arr(mark);
                return Err(self.eof());
            };
            match sep_byte {
                b',' => ctx = Ctx::ArrayValue,
                b']' => break,
                b':' => {
                    self.cleanup_arr(mark);
                    return Err(self.syntax("unexpected ':'", sep_off));
                },
                _ => {
                    self.cleanup_arr(mark);
                    return Err(self.syntax("expected ',' or ']'", sep_off));
                },
            }
        }
        let count = self.arr.len() - mark;
        let list = unsafe { PyList_New(count.cast_signed()) };
        if list.is_null() {
            self.cleanup_arr(mark);
            return Err(Fail);
        }
        for i in 0..count {
            let item = self.arr[mark + i];
            // SAFETY: `i < count` matches the size passed to `PyList_New`; the
            // write steals `item`.
            unsafe { ffi::list_set_item(list, i.cast_signed(), item) };
        }
        self.arr.truncate(mark);
        unsafe { PyRef::from_new(list) }.map_err(|()| Fail)
    }

    fn parse_object(&mut self, open_off: usize, depth: usize) -> PResult<PyRef> {
        if depth >= MAX_DEPTH {
            return Err(Self::fail(Error::at(
                ErrorKind::DepthLimitExceeded,
                self.bytes,
                open_off,
            )));
        }
        if self.peek_byte() == Some(b'}') {
            self.pos += 1;
            let dict = unsafe { PyDict_New() };
            return unsafe { PyRef::from_new(dict) }.map_err(|()| Fail);
        }
        let mark = self.pairs.len();
        let child_depth = depth + 1;
        let mut first_key = true;
        loop {
            let Some((key_off, key_byte)) = self.next_entry() else {
                self.cleanup_pairs(mark);
                return Err(self.eof());
            };
            if key_byte != b'"' {
                let message = if first_key && key_byte == b',' {
                    "unexpected ','"
                } else {
                    "expected string key"
                };
                self.cleanup_pairs(mark);
                return Err(self.syntax(message, key_off));
            }
            let key_text =
                match parse_string_spanned(self.bytes, key_off, &mut self.clean, &mut self.dirty) {
                    Ok(s) => s,
                    Err(err) => {
                        self.cleanup_pairs(mark);
                        return Err(Self::fail(err));
                    },
                };
            let key = match self.key_ref(key_text) {
                Ok(key) => key,
                Err(fail) => {
                    self.cleanup_pairs(mark);
                    return Err(fail);
                },
            };
            let Some((colon_off, colon_byte)) = self.next_entry() else {
                drop(key);
                self.cleanup_pairs(mark);
                return Err(self.eof());
            };
            if colon_byte != b':' {
                drop(key);
                self.cleanup_pairs(mark);
                return Err(self.syntax("expected ':'", colon_off));
            }
            let value_result = if let Some(result) = self.parse_inline_scalar() {
                result
            } else {
                self.parse_value(Ctx::ObjectValue, child_depth)
            };
            let value = match value_result {
                Ok(value) => value,
                Err(fail) => {
                    drop(key);
                    self.cleanup_pairs(mark);
                    return Err(fail);
                },
            };
            self.pairs.push((key.into_raw(), value.into_raw()));
            let Some((sep_off, sep_byte)) = self.next_entry() else {
                self.cleanup_pairs(mark);
                return Err(self.eof());
            };
            match sep_byte {
                b',' => {
                    first_key = false;
                },
                b'}' => break,
                _ => {
                    self.cleanup_pairs(mark);
                    return Err(self.syntax("expected ',' or '}'", sep_off));
                },
            }
        }
        let count = self.pairs.len() - mark;
        let dict = unsafe { _PyDict_NewPresized(count.cast_signed()) };
        if dict.is_null() {
            self.cleanup_pairs(mark);
            return Err(Fail);
        }
        for i in 0..count {
            let (key, value) = self.pairs[mark + i];
            let rc = unsafe { PyDict_SetItem(dict, key, value) };
            if rc < 0 {
                // The failed pair is still owned by the arena; release it with
                // the rest of the uninserted tail.
                for &(tail_key, tail_value) in &self.pairs[mark + i..] {
                    unsafe {
                        _Py_DecRef(tail_key);
                        _Py_DecRef(tail_value);
                    }
                }
                self.pairs.truncate(mark);
                unsafe { _Py_DecRef(dict) };
                return Err(Fail);
            }
            unsafe {
                _Py_DecRef(key);
                _Py_DecRef(value);
            }
        }
        self.pairs.truncate(mark);
        unsafe { PyRef::from_new(dict) }.map_err(|()| Fail)
    }
}

/// Parse UTF-8 JSON bytes into a Python object.
pub fn loads_utf8(bytes: &[u8]) -> PResult<PyRef> {
    let mut bufs = Stage1Buffers::take(bytes.len());
    if let Err(err) = simd::build_index(
        bytes,
        &mut bufs.index,
        &mut bufs.spans,
        &mut bufs.dirty_spans,
    ) {
        raise_crate_error(&err);
        return Err(Fail);
    }
    let mut builder = Builder {
        bytes,
        index: &bufs.index,
        pos: 0,
        clean: SpanCursor::new(&bufs.spans),
        dirty: SpanCursor::new(&bufs.dirty_spans),
        keys: KeyCache::new(),
        arr: Vec::new(),
        pairs: Vec::new(),
    };
    builder.parse_root()
}

/// Parse a Python `str` (already valid UTF-8) or bytes-like object.
pub fn loads(obj: *mut PyObject) -> PResult<PyRef> {
    unsafe {
        if ffi::is_unicode(obj) {
            let mut len: isize = 0;
            let ptr = ffi::PyUnicode_AsUTF8AndSize(obj, core::ptr::from_mut(&mut len));
            if ptr.is_null() {
                return Err(Fail);
            }
            let bytes = core::slice::from_raw_parts(ptr.cast::<u8>(), len.cast_unsigned());
            return loads_utf8(bytes);
        }
        if ffi::is_bytes(obj) {
            let mut ptr: *mut c_char = core::ptr::null_mut();
            let mut len: isize = 0;
            if ffi::PyBytes_AsStringAndSize(
                obj,
                core::ptr::from_mut(&mut ptr),
                core::ptr::from_mut(&mut len),
            ) < 0
            {
                return Err(Fail);
            }
            let bytes = core::slice::from_raw_parts(ptr.cast::<u8>(), len.cast_unsigned());
            return loads_checked_utf8(bytes);
        }
        let mut view = core::mem::MaybeUninit::<ffi::Py_buffer>::zeroed();
        if ffi::PyObject_GetBuffer(obj, view.as_mut_ptr(), ffi::PY_BUF_SIMPLE) < 0 {
            return Err(Fail);
        }
        let mut view = view.assume_init();
        let bytes = if view.len == 0 {
            &[][..]
        } else if view.buf.is_null() {
            ffi::PyBuffer_Release(core::ptr::from_mut(&mut view));
            raise_value_error("buffer is not contiguous");
            return Err(Fail);
        } else {
            core::slice::from_raw_parts(view.buf.cast::<u8>(), view.len.cast_unsigned())
        };
        let result = loads_checked_utf8(bytes);
        ffi::PyBuffer_Release(core::ptr::from_mut(&mut view));
        result
    }
}

fn loads_checked_utf8(bytes: &[u8]) -> PResult<PyRef> {
    if let Err(err) = simdutf8::compat::from_utf8(bytes) {
        let error = Error::at(ErrorKind::InvalidUtf8, bytes, err.valid_up_to());
        raise_crate_error(&error);
        return Err(Fail);
    }
    loads_utf8(bytes)
}
