//! CPython C-API extension support behind the `python` feature.
//!
//! The cdylib crate exports `PyInit__solitary_json`, which calls
//! [`init_module`]. All functions take `METH_O` arguments so no tuple packing
//! happens on the hot call path.

mod dump;
mod ffi;
mod parse;

use core::{
    ffi::{c_char, c_void},
    sync::atomic::{AtomicPtr, Ordering},
};
use std::ffi::CString;

use ffi::{
    METH_O, PYTHON_API_VERSION, PyMethodDef, PyModule_AddObjectRef, PyModule_Create2, PyModuleDef,
    PyModuleDef_Init, PyObject, PyRef,
};

pub(crate) type PResult<T> = Result<T, Fail>;

/// Marker for an error already reported to the interpreter.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Fail;

static DECODE_ERROR: AtomicPtr<PyObject> = AtomicPtr::new(core::ptr::null_mut());

fn decode_exception() -> *mut PyObject {
    let ptr = DECODE_ERROR.load(Ordering::Relaxed);
    if ptr.is_null() {
        unsafe { ffi::PyExc_ValueError }
    } else {
        ptr
    }
}

fn set_error(exc: *mut PyObject, message: &str) {
    // CPython copies the message into the exception object; an interior NUL
    // cannot cross `PyErr_SetString`.
    let owned;
    let text = if message.as_bytes().contains(&0) {
        owned = message.replace('\0', "\\u0000");
        &owned
    } else {
        message
    };
    let c = CString::new(text).unwrap_or_default();
    unsafe { ffi::PyErr_SetString(exc, c.as_ptr()) };
}

fn kind_message(kind: &crate::ErrorKind) -> String {
    use crate::ErrorKind;
    match kind {
        ErrorKind::UnexpectedEof => "unexpected end of input".into(),
        ErrorKind::InvalidUtf8 => "invalid UTF-8".into(),
        ErrorKind::InvalidNumber => "invalid number".into(),
        ErrorKind::InvalidEscape => "invalid escape sequence".into(),
        ErrorKind::InvalidUnicodeEscape => "invalid unicode escape".into(),
        ErrorKind::UnterminatedString => "unterminated string".into(),
        ErrorKind::TrailingCharacters => "trailing characters".into(),
        ErrorKind::DepthLimitExceeded => "depth limit exceeded".into(),
        ErrorKind::Syntax(message) | ErrorKind::Custom(message) => message.to_string(),
    }
}

pub(crate) fn raise_crate_error(err: &crate::Error) -> Fail {
    let message = format!(
        "{}: line {}, column {} (char {})",
        kind_message(err.kind()),
        err.line(),
        err.column(),
        err.offset()
    );
    set_error(decode_exception(), &message);
    Fail
}

pub(crate) fn raise_value_error(message: &str) -> Fail {
    set_error(unsafe { ffi::PyExc_ValueError }, message);
    Fail
}

pub(crate) fn raise_circular_reference() -> Fail {
    raise_value_error("circular reference detected")
}

pub(crate) fn raise_recursion() -> Fail {
    set_error(
        unsafe { ffi::PyExc_RecursionError },
        "maximum nesting depth exceeded while serializing JSON",
    );
    Fail
}

fn type_name(obj: *mut PyObject) -> String {
    unsafe {
        let type_obj = ffi::type_ptr(obj).cast::<PyObject>();
        let name = ffi::PyObject_GetAttrString(type_obj, c"__name__".as_ptr());
        if name.is_null() {
            ffi::PyErr_Clear();
            return "object".into();
        }
        let Ok(name) = PyRef::from_new(name) else {
            return "object".into();
        };
        let mut len: isize = 0;
        let ptr = ffi::PyUnicode_AsUTF8AndSize(name.as_ptr(), core::ptr::from_mut(&mut len));
        if ptr.is_null() {
            ffi::PyErr_Clear();
            return "object".into();
        }
        let bytes = core::slice::from_raw_parts(ptr.cast::<u8>(), len.cast_unsigned());
        String::from_utf8_lossy(bytes).into_owned()
    }
}

pub(crate) fn raise_unsupported_object(obj: *mut PyObject) -> Fail {
    let name = type_name(obj);
    set_error(
        unsafe { ffi::PyExc_TypeError },
        &format!("Object of type {name} is not JSON serializable"),
    );
    Fail
}

pub(crate) fn raise_bad_key(key: *mut PyObject) -> Fail {
    let name = type_name(key);
    set_error(
        unsafe { ffi::PyExc_TypeError },
        &format!("keys must be str, bool, int, float, or None, not {name}"),
    );
    Fail
}

fn finish(result: PResult<PyRef>) -> *mut PyObject {
    if let Ok(obj) = result {
        return obj.into_raw();
    }
    if unsafe { ffi::PyErr_Occurred().is_null() } {
        set_error(
            unsafe { ffi::PyExc_MemoryError },
            "out of memory in solitary_json",
        );
    }
    core::ptr::null_mut()
}

/// # Safety
/// CPython passes valid `PyObject*` arguments.
unsafe extern "C" fn loads_entry(_module: *mut PyObject, arg: *mut PyObject) -> *mut PyObject {
    finish(parse::loads(arg))
}

/// # Safety
/// CPython passes valid `PyObject*` arguments.
unsafe extern "C" fn dumps_entry(_module: *mut PyObject, arg: *mut PyObject) -> *mut PyObject {
    finish(dump::dumps(arg, false, false))
}

/// # Safety
/// CPython passes valid `PyObject*` arguments.
unsafe extern "C" fn dumps_pretty_entry(
    _module: *mut PyObject,
    arg: *mut PyObject,
) -> *mut PyObject {
    finish(dump::dumps(arg, true, false))
}

/// # Safety
/// CPython passes valid `PyObject*` arguments.
unsafe extern "C" fn dumps_bytes_entry(
    _module: *mut PyObject,
    arg: *mut PyObject,
) -> *mut PyObject {
    finish(dump::dumps(arg, false, true))
}

static METHODS: [PyMethodDef; 5] = [
    PyMethodDef {
        ml_name: c"loads".as_ptr(),
        ml_meth: Some(loads_entry),
        ml_flags: METH_O,
        ml_doc:
            b"loads(obj, /)\n--\n\nParse JSON from str or bytes-like object into Python objects."
                .as_ptr()
                .cast::<c_char>(),
    },
    PyMethodDef {
        ml_name: c"dumps".as_ptr(),
        ml_meth: Some(dumps_entry),
        ml_flags: METH_O,
        ml_doc: c"dumps(obj, /)\n--\n\nSerialize Python objects to compact JSON text."
            .as_ptr()
            .cast::<c_char>(),
    },
    PyMethodDef {
        ml_name: c"dumps_pretty".as_ptr(),
        ml_meth: Some(dumps_pretty_entry),
        ml_flags: METH_O,
        ml_doc:
            b"dumps_pretty(obj, /)\n--\n\nSerialize Python objects to two-space indented JSON text."
                .as_ptr()
                .cast::<c_char>(),
    },
    PyMethodDef {
        ml_name: c"dumps_bytes".as_ptr(),
        ml_meth: Some(dumps_bytes_entry),
        ml_flags: METH_O,
        ml_doc: c"dumps_bytes(obj, /)\n--\n\nSerialize Python objects to compact UTF-8 JSON bytes."
            .as_ptr()
            .cast::<c_char>(),
    },
    PyMethodDef {
        ml_name: core::ptr::null(),
        ml_meth: None,
        ml_flags: 0,
        ml_doc: core::ptr::null(),
    },
];

/// Initialize the extension module; called from the cdylib `PyInit` symbol.
///
/// # Safety
///
/// Must be called by CPython with the GIL held during module import.
#[must_use]
pub unsafe fn init_module() -> *mut c_void {
    unsafe {
        let def = Box::leak(Box::new(core::mem::zeroed::<PyModuleDef>()));
        def.m_name = c"solitary_json._solitary_json".as_ptr();
        def.m_doc = c"Strict RFC 8259 JSON for Python, backed by solitary-json."
            .as_ptr()
            .cast::<c_char>();
        def.m_size = -1;
        def.m_methods = METHODS.as_ptr().cast_mut();
        PyModuleDef_Init(def);
        let module = PyModule_Create2(def, PYTHON_API_VERSION);
        if module.is_null() {
            return core::ptr::null_mut();
        }
        let exc = ffi::PyErr_NewException(
            c"solitary_json.JSONDecodeError".as_ptr(),
            ffi::PyExc_ValueError,
            core::ptr::null_mut(),
        );
        if exc.is_null() {
            ffi::_Py_DecRef(module);
            return core::ptr::null_mut();
        }
        let rc = PyModule_AddObjectRef(module, c"JSONDecodeError".as_ptr(), exc);
        if rc < 0 {
            ffi::_Py_DecRef(exc);
            ffi::_Py_DecRef(module);
            return core::ptr::null_mut();
        }
        ffi::_Py_IncRef(exc);
        DECODE_ERROR.store(exc, Ordering::Relaxed);
        ffi::_Py_DecRef(exc);
        module.cast::<c_void>()
    }
}
