//! Python object to JSON serializer over the shared JSON writer core.
//!
//! Traverses Python containers through the CPython C API and feeds the
//! existing compact/pretty writer (`Writer<VecSink, PRETTY>`), so output is
//! byte-identical to `to_string`/`to_string_pretty` on the DOM path. Floats
//! format through `zmij`; Python's own `repr` formatting never runs.

use core::ffi::{c_char, c_int};

use super::{
    Fail, PResult, ffi, raise_bad_key, raise_circular_reference, raise_recursion,
    raise_unsupported_object, raise_value_error,
};
use crate::{
    MAX_DEPTH,
    dom_ser::{VecSink, Writer},
};

/// Hard recursion bound independent of `sys.setrecursionlimit`; parsed
/// documents stop at `MAX_DEPTH`, user-built objects have this much headroom.
const DUMP_MAX_DEPTH: usize = 2 * MAX_DEPTH;

struct Serializer<const PRETTY: bool> {
    writer: Writer<VecSink, PRETTY>,
    active: Vec<*mut ffi::PyObject>,
}

impl<const PRETTY: bool> Serializer<PRETTY> {
    fn new() -> Self {
        Self {
            writer: Writer::new(VecSink::for_serialization()),
            active: Vec::with_capacity(16),
        }
    }

    fn write(&mut self, obj: *mut ffi::PyObject, depth: usize) -> PResult<()> {
        if depth >= DUMP_MAX_DEPTH {
            raise_recursion();
            return Err(Fail);
        }
        unsafe {
            if obj == ffi::none_ptr() {
                self.writer.write_raw(b"null");
                return Ok(());
            }
            if obj == ffi::true_ptr() {
                self.writer.write_raw(b"true");
                return Ok(());
            }
            if obj == ffi::false_ptr() {
                self.writer.write_raw(b"false");
                return Ok(());
            }
            let ty = ffi::type_ptr(obj);
            if ty == core::ptr::addr_of_mut!(ffi::PyUnicode_Type) {
                return self.write_unicode(obj);
            }
            if ty == core::ptr::addr_of_mut!(ffi::PyDict_Type) {
                return self.write_dict(obj, depth);
            }
            if ty == core::ptr::addr_of_mut!(ffi::PyList_Type) {
                return self.write_sequence(obj, false, depth);
            }
            if ty == core::ptr::addr_of_mut!(ffi::PyLong_Type) {
                return self.write_int(obj);
            }
            if ty == core::ptr::addr_of_mut!(ffi::PyFloat_Type) {
                self.write_float(ffi::float_value(obj));
                return Ok(());
            }
            if ty == core::ptr::addr_of_mut!(ffi::PyTuple_Type) {
                return self.write_sequence(obj, true, depth);
            }
            if ffi::is_unicode(obj) {
                return self.write_unicode(obj);
            }
            if ffi::is_dict(obj) {
                return self.write_dict(obj, depth);
            }
            if ffi::is_list(obj) {
                return self.write_sequence(obj, false, depth);
            }
            if ffi::is_tuple(obj) {
                return self.write_sequence(obj, true, depth);
            }
            if ffi::is_long(obj) {
                return self.write_int(obj);
            }
            if ffi::is_float(obj) {
                self.write_float(ffi::float_value(obj));
                return Ok(());
            }
        }
        raise_unsupported_object(obj);
        Err(Fail)
    }

    fn write_unicode(&mut self, obj: *mut ffi::PyObject) -> PResult<()> {
        let mut len: isize = 0;
        let ptr = unsafe { ffi::PyUnicode_AsUTF8AndSize(obj, core::ptr::from_mut(&mut len)) };
        if ptr.is_null() {
            return Err(Fail);
        }
        let bytes = unsafe { core::slice::from_raw_parts(ptr.cast::<u8>(), len.cast_unsigned()) };
        // SAFETY: `PyUnicode_AsUTF8AndSize` returns the UTF-8 encoding of a
        // Unicode string, which is valid UTF-8 on success.
        let text = unsafe { core::str::from_utf8_unchecked(bytes) };
        self.writer.write_escaped(text);
        Ok(())
    }

    fn write_float(&mut self, value: f64) {
        self.writer.write_f64(value);
    }

    fn write_int(&mut self, obj: *mut ffi::PyObject) -> PResult<()> {
        let mut overflow: c_int = 0;
        let value =
            unsafe { ffi::PyLong_AsLongLongAndOverflow(obj, core::ptr::from_mut(&mut overflow)) };
        if overflow == 0 {
            self.writer.write_i64(value);
            return Ok(());
        }
        if overflow > 0 {
            let value = unsafe { ffi::PyLong_AsUnsignedLongLong(obj) };
            if unsafe { ffi::PyErr_Occurred() }.is_null() {
                self.writer.write_u64(value);
                return Ok(());
            }
            unsafe { ffi::PyErr_Clear() };
        }
        // Big integers fall back to their decimal string representation.
        let text = unsafe { ffi::PyObject_Str(obj) };
        let text = unsafe { ffi::PyRef::from_new(text) }.map_err(|()| Fail)?;
        let mut len: isize = 0;
        let ptr =
            unsafe { ffi::PyUnicode_AsUTF8AndSize(text.as_ptr(), core::ptr::from_mut(&mut len)) };
        if ptr.is_null() {
            return Err(Fail);
        }
        let bytes = unsafe { core::slice::from_raw_parts(ptr.cast::<u8>(), len.cast_unsigned()) };
        self.writer.write_raw(bytes);
        Ok(())
    }

    fn check_cycle(&mut self, obj: *mut ffi::PyObject) -> PResult<()> {
        if self.active.contains(&obj) {
            raise_circular_reference();
            return Err(Fail);
        }
        self.active.push(obj);
        Ok(())
    }

    fn write_sequence(
        &mut self,
        obj: *mut ffi::PyObject,
        is_tuple: bool,
        depth: usize,
    ) -> PResult<()> {
        self.check_cycle(obj)?;
        let result = self.write_sequence_body(obj, is_tuple, depth);
        self.active.pop();
        result
    }

    fn write_sequence_body(
        &mut self,
        obj: *mut ffi::PyObject,
        is_tuple: bool,
        depth: usize,
    ) -> PResult<()> {
        let len = unsafe {
            if is_tuple {
                ffi::tuple_len(obj)
            } else {
                ffi::list_len(obj)
            }
        };
        self.writer.write_byte(b'[');
        if len == 0 {
            self.writer.after_items(true, b']');
            return Ok(());
        }
        let mut first = true;
        for i in 0..len {
            self.writer.before_item(first);
            first = false;
            let item = unsafe {
                if is_tuple {
                    ffi::tuple_item(obj, i)
                } else {
                    ffi::list_item(obj, i)
                }
            };
            self.write(item, depth + 1)?;
        }
        self.writer.after_items(false, b']');
        Ok(())
    }

    fn write_dict(&mut self, obj: *mut ffi::PyObject, depth: usize) -> PResult<()> {
        self.check_cycle(obj)?;
        let result = self.write_dict_body(obj, depth);
        self.active.pop();
        result
    }

    fn write_dict_body(&mut self, obj: *mut ffi::PyObject, depth: usize) -> PResult<()> {
        let len = unsafe { ffi::PyDict_Size(obj) };
        if len < 0 {
            return Err(Fail);
        }
        self.writer.write_byte(b'{');
        if len == 0 {
            self.writer.after_items(true, b'}');
            return Ok(());
        }
        let mut pos: isize = 0;
        let mut first = true;
        loop {
            let mut key: *mut ffi::PyObject = core::ptr::null_mut();
            let mut value: *mut ffi::PyObject = core::ptr::null_mut();
            let more = unsafe {
                ffi::PyDict_Next(
                    obj,
                    core::ptr::from_mut(&mut pos),
                    core::ptr::from_mut(&mut key),
                    core::ptr::from_mut(&mut value),
                )
            };
            if more == 0 {
                break;
            }
            self.writer.before_item(first);
            first = false;
            self.write_key(key)?;
            self.writer.write_key_value_separator();
            self.write(value, depth + 1)?;
        }
        self.writer.after_items(false, b'}');
        Ok(())
    }

    fn write_key(&mut self, key: *mut ffi::PyObject) -> PResult<()> {
        unsafe {
            if ffi::is_unicode(key) {
                let mut len: isize = 0;
                let ptr = ffi::PyUnicode_AsUTF8AndSize(key, core::ptr::from_mut(&mut len));
                if ptr.is_null() {
                    return Err(Fail);
                }
                let bytes = core::slice::from_raw_parts(ptr.cast::<u8>(), len.cast_unsigned());
                let text = core::str::from_utf8_unchecked(bytes);
                self.writer.write_escaped(text);
                return Ok(());
            }
            if key == ffi::true_ptr() {
                self.writer.write_escaped("true");
                return Ok(());
            }
            if key == ffi::false_ptr() {
                self.writer.write_escaped("false");
                return Ok(());
            }
            if key == ffi::none_ptr() {
                self.writer.write_escaped("null");
                return Ok(());
            }
            if ffi::is_long(key) {
                self.writer.write_byte(b'"');
                self.write_int(key)?;
                self.writer.write_byte(b'"');
                return Ok(());
            }
            if ffi::is_float(key) {
                let value = ffi::float_value(key);
                if !value.is_finite() {
                    raise_value_error("float key must be finite");
                    return Err(Fail);
                }
                self.writer.write_byte(b'"');
                self.write_float(value);
                self.writer.write_byte(b'"');
                return Ok(());
            }
        }
        raise_bad_key(key);
        Err(Fail)
    }

    fn finish(self) -> Vec<u8> {
        self.writer.out.into_vec()
    }
}

fn dumps_vec<const PRETTY: bool>(obj: *mut ffi::PyObject) -> PResult<Vec<u8>> {
    let mut serializer = Serializer::<PRETTY>::new();
    serializer.write(obj, 0)?;
    Ok(serializer.finish())
}

/// Serialize a Python object to JSON text (`pretty` selects two-space layout).
pub fn dumps(obj: *mut ffi::PyObject, pretty: bool, as_bytes: bool) -> PResult<ffi::PyRef> {
    let bytes = if pretty {
        dumps_vec::<true>(obj)?
    } else {
        dumps_vec::<false>(obj)?
    };
    let ptr = unsafe {
        if as_bytes {
            ffi::PyBytes_FromStringAndSize(
                bytes.as_ptr().cast::<c_char>(),
                bytes.len().cast_signed(),
            )
        } else {
            ffi::PyUnicode_FromStringAndSize(
                bytes.as_ptr().cast::<c_char>(),
                bytes.len().cast_signed(),
            )
        }
    };
    unsafe { ffi::PyRef::from_new(ptr) }.map_err(|()| Fail)
}
