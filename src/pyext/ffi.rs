//! Raw CPython C-API declarations for the optional Python extension.
//!
//! Targets the standard GIL CPython builds of 3.10 and newer: `PyObject` is
//! two machine words (`Py_ssize_t` refcount word and `ob_type`), which is the
//! non-limited-API layout in that range. Reference counting goes through the
//! exported `_Py_IncRef`/`_Py_DecRef` functions so immortal-object flags and
//! future refcount encoding stay in CPython's hands.

#![allow(
    non_camel_case_types,
    non_snake_case,
    dead_code,
    clippy::struct_field_names,
    clippy::missing_safety_doc
)]

use core::ffi::{c_char, c_int, c_void};

pub type Py_ssize_t = isize;

#[repr(C)]
pub struct PyObject {
    _refcnt_word: Py_ssize_t,
    pub ob_type: *mut PyTypeObject,
}

#[repr(C)]
pub struct PyTypeObject {
    _private: [u8; 0],
}

/// Exact CPython layout: `PyObject_HEAD` followed by the double.
#[repr(C)]
pub struct PyFloatObject {
    _ob_base: PyObject,
    pub ob_fval: f64,
}

#[repr(C)]
pub struct PyVarObject {
    pub ob_base: PyObject,
    pub ob_size: Py_ssize_t,
}

/// CPython layout of a list or list subclass.
#[repr(C)]
pub struct PyListObject {
    pub ob_base: PyVarObject,
    pub ob_item: *mut *mut PyObject,
    pub allocated: Py_ssize_t,
}

/// CPython layout of a tuple or tuple subclass.
#[repr(C)]
pub struct PyTupleObject {
    pub ob_base: PyVarObject,
    pub ob_hash: isize,
    pub ob_item: [*mut PyObject; 1],
}

#[repr(C)]
pub struct Py_buffer {
    pub buf: *mut c_void,
    pub obj: *mut PyObject,
    pub len: Py_ssize_t,
    pub itemsize: Py_ssize_t,
    pub readonly: c_int,
    pub ndim: c_int,
    pub format: *mut c_char,
    pub shape: *mut Py_ssize_t,
    pub strides: *mut Py_ssize_t,
    pub suboffsets: *mut Py_ssize_t,
    pub internal: *mut c_void,
}

pub type PyCFunction = Option<unsafe extern "C" fn(*mut PyObject, *mut PyObject) -> *mut PyObject>;

#[repr(C)]
pub struct PyMethodDef {
    pub ml_name: *const c_char,
    pub ml_meth: PyCFunction,
    pub ml_flags: c_int,
    pub ml_doc: *const c_char,
}

unsafe impl Sync for PyMethodDef {}

#[repr(C)]
pub struct PyModuleDef_Base {
    pub ob_base: PyObject,
    pub m_init: Option<unsafe extern "C" fn() -> *mut PyObject>,
    pub m_index: Py_ssize_t,
    pub m_copy: *mut PyObject,
}

#[repr(C)]
pub struct PyModuleDef {
    pub m_base: PyModuleDef_Base,
    pub m_name: *const c_char,
    pub m_doc: *const c_char,
    pub m_size: Py_ssize_t,
    pub m_methods: *mut PyMethodDef,
    pub m_slots: *mut c_void,
    pub m_traverse: *mut c_void,
    pub m_clear: *mut c_void,
    pub m_free: *mut c_void,
}

pub const METH_O: c_int = 0x0008;
pub const PYTHON_API_VERSION: c_int = 1013;
pub const PY_BUF_SIMPLE: c_int = 0;

// Windows link.exe can only resolve data imports through dllimport
// (`__imp_`) references; the `link` attribute makes rustc emit them for the
// statics below. `pythonXY` is an alias the extension build script binds to
// the versioned import library of the linked interpreter. Other platforms
// resolve the symbols from the interpreter at load time.
#[cfg_attr(windows, link(name = "pythonXY"))]
unsafe extern "C" {
    pub fn _Py_IncRef(o: *mut PyObject);
    pub fn _Py_DecRef(o: *mut PyObject);
    pub fn PyObject_Str(o: *mut PyObject) -> *mut PyObject;
    pub fn PyObject_GetAttrString(o: *mut PyObject, name: *const c_char) -> *mut PyObject;
    pub fn PyType_IsSubtype(a: *mut PyTypeObject, b: *mut PyTypeObject) -> c_int;

    pub fn PyModule_Create2(def: *mut PyModuleDef, apiver: c_int) -> *mut PyObject;
    pub fn PyModuleDef_Init(def: *mut PyModuleDef) -> *mut PyObject;
    pub fn PyModule_AddObjectRef(
        module: *mut PyObject,
        name: *const c_char,
        value: *mut PyObject,
    ) -> c_int;
    pub fn PyErr_NewException(
        name: *const c_char,
        base: *mut PyObject,
        dict: *mut PyObject,
    ) -> *mut PyObject;

    pub fn PyErr_SetString(exc: *mut PyObject, msg: *const c_char);
    pub fn PyErr_Occurred() -> *mut PyObject;
    pub fn PyErr_Clear();

    pub fn PyUnicode_FromStringAndSize(s: *const c_char, n: Py_ssize_t) -> *mut PyObject;
    pub fn PyBytes_FromStringAndSize(s: *const c_char, n: Py_ssize_t) -> *mut PyObject;
    pub fn PyUnicode_AsUTF8AndSize(o: *mut PyObject, size: *mut Py_ssize_t) -> *const c_char;
    pub fn PyBytes_AsStringAndSize(
        o: *mut PyObject,
        buf: *mut *mut c_char,
        len: *mut Py_ssize_t,
    ) -> c_int;
    pub fn PyObject_GetBuffer(o: *mut PyObject, view: *mut Py_buffer, flags: c_int) -> c_int;
    pub fn PyBuffer_Release(view: *mut Py_buffer);

    pub fn PyDict_New() -> *mut PyObject;
    pub fn _PyDict_NewPresized(n: Py_ssize_t) -> *mut PyObject;
    pub fn PyDict_SetItem(d: *mut PyObject, key: *mut PyObject, value: *mut PyObject) -> c_int;
    pub fn PyDict_Next(
        d: *mut PyObject,
        pos: *mut Py_ssize_t,
        key: *mut *mut PyObject,
        value: *mut *mut PyObject,
    ) -> c_int;
    pub fn PyDict_Size(d: *mut PyObject) -> Py_ssize_t;

    pub fn PyList_New(n: Py_ssize_t) -> *mut PyObject;
    pub fn PyList_SetItem(list: *mut PyObject, i: Py_ssize_t, item: *mut PyObject) -> c_int;
    pub fn PyList_GetItem(list: *mut PyObject, i: Py_ssize_t) -> *mut PyObject;
    pub fn PyList_Size(list: *mut PyObject) -> Py_ssize_t;

    pub fn PyTuple_Size(tuple: *mut PyObject) -> Py_ssize_t;
    pub fn PyTuple_GetItem(tuple: *mut PyObject, i: Py_ssize_t) -> *mut PyObject;

    pub fn PyLong_FromLongLong(v: i64) -> *mut PyObject;
    pub fn PyLong_FromUnsignedLongLong(v: u64) -> *mut PyObject;
    pub fn PyLong_AsLongLongAndOverflow(o: *mut PyObject, overflow: *mut c_int) -> i64;
    pub fn PyLong_AsUnsignedLongLong(o: *mut PyObject) -> u64;
    pub fn PyLong_FromString(s: *const c_char, end: *mut *mut c_char, base: c_int)
    -> *mut PyObject;

    pub fn PyFloat_FromDouble(v: f64) -> *mut PyObject;

    pub static mut PyUnicode_Type: PyTypeObject;
    pub static mut PyBytes_Type: PyTypeObject;
    pub static mut PyList_Type: PyTypeObject;
    pub static mut PyTuple_Type: PyTypeObject;
    pub static mut PyDict_Type: PyTypeObject;
    pub static mut PyLong_Type: PyTypeObject;
    pub static mut PyFloat_Type: PyTypeObject;
    pub static mut PyBool_Type: PyTypeObject;

    pub static PyExc_ValueError: *mut PyObject;
    pub static PyExc_TypeError: *mut PyObject;
    pub static PyExc_RecursionError: *mut PyObject;
    pub static PyExc_MemoryError: *mut PyObject;

    pub static _Py_NoneStruct: PyObject;
    pub static _Py_TrueStruct: PyObject;
    pub static _Py_FalseStruct: PyObject;
}

/// Owned reference with automatic decrement on drop.
pub struct PyRef(*mut PyObject);

impl PyRef {
    /// Adopt a new reference; a null pointer means an exception is set.
    #[inline]
    pub unsafe fn from_new(ptr: *mut PyObject) -> Result<Self, ()> {
        if ptr.is_null() {
            Err(())
        } else {
            Ok(Self(ptr))
        }
    }

    /// Take a new reference to a borrowed object.
    #[inline]
    pub unsafe fn from_borrowed(ptr: *mut PyObject) -> Self {
        unsafe { _Py_IncRef(ptr) };
        Self(ptr)
    }

    #[inline]
    pub fn as_ptr(&self) -> *mut PyObject {
        self.0
    }

    #[inline]
    pub fn into_raw(self) -> *mut PyObject {
        let ptr = self.0;
        core::mem::forget(self);
        ptr
    }
}

impl Drop for PyRef {
    #[inline]
    fn drop(&mut self) {
        unsafe { _Py_DecRef(self.0) };
    }
}

#[inline]
pub unsafe fn inc_ref(o: *mut PyObject) {
    unsafe { _Py_IncRef(o) };
}

#[inline]
pub unsafe fn dec_ref(o: *mut PyObject) {
    unsafe { _Py_DecRef(o) };
}

#[inline]
pub fn type_ptr(o: *mut PyObject) -> *mut PyTypeObject {
    unsafe { (*o).ob_type }
}

#[inline]
pub fn is_exact(o: *mut PyObject, ty: *mut PyTypeObject) -> bool {
    type_ptr(o) == ty
}

/// Exact type check first, subtype query only for non-exact types.
#[inline]
pub fn is_instance(o: *mut PyObject, ty: *mut PyTypeObject) -> bool {
    let actual = type_ptr(o);
    actual == ty || unsafe { PyType_IsSubtype(actual, ty) != 0 }
}

#[inline]
pub unsafe fn none_ptr() -> *mut PyObject {
    core::ptr::addr_of!(_Py_NoneStruct).cast_mut()
}

#[inline]
pub unsafe fn true_ptr() -> *mut PyObject {
    core::ptr::addr_of!(_Py_TrueStruct).cast_mut()
}

#[inline]
pub unsafe fn false_ptr() -> *mut PyObject {
    core::ptr::addr_of!(_Py_FalseStruct).cast_mut()
}

#[inline]
pub fn is_none(o: *mut PyObject) -> bool {
    o == unsafe { none_ptr() }
}

macro_rules! type_check {
    ($name:ident, $exact:ident, $sym:ident) => {
        #[inline]
        pub fn $exact(o: *mut PyObject) -> bool {
            is_exact(o, core::ptr::addr_of_mut!($sym))
        }

        #[inline]
        pub fn $name(o: *mut PyObject) -> bool {
            is_instance(o, core::ptr::addr_of_mut!($sym))
        }
    };
}

type_check!(is_unicode, is_unicode_exact, PyUnicode_Type);
type_check!(is_bytes, is_bytes_exact, PyBytes_Type);
type_check!(is_list, is_list_exact, PyList_Type);
type_check!(is_tuple, is_tuple_exact, PyTuple_Type);
type_check!(is_dict, is_dict_exact, PyDict_Type);
type_check!(is_long, is_long_exact, PyLong_Type);
type_check!(is_float, is_float_exact, PyFloat_Type);

#[inline]
pub unsafe fn list_len(o: *mut PyObject) -> Py_ssize_t {
    unsafe { (*o.cast::<PyListObject>()).ob_base.ob_size }
}

#[inline]
pub unsafe fn list_item(o: *mut PyObject, i: Py_ssize_t) -> *mut PyObject {
    unsafe { *(*o.cast::<PyListObject>()).ob_item.add(i.cast_unsigned()) }
}

/// Store an item into a freshly allocated list slot, stealing `item`.
/// Matches CPython's `PyList_SET_ITEM` fast path; requires `i < list_len(o)`.
#[inline]
pub unsafe fn list_set_item(o: *mut PyObject, i: Py_ssize_t, item: *mut PyObject) {
    unsafe {
        *(*o.cast::<PyListObject>()).ob_item.add(i.cast_unsigned()) = item;
    }
}

#[inline]
pub unsafe fn tuple_len(o: *mut PyObject) -> Py_ssize_t {
    unsafe { (*o.cast::<PyTupleObject>()).ob_base.ob_size }
}

#[inline]
pub unsafe fn tuple_item(o: *mut PyObject, i: Py_ssize_t) -> *mut PyObject {
    unsafe {
        *core::ptr::addr_of!((*o.cast::<PyTupleObject>()).ob_item)
            .cast::<*mut PyObject>()
            .add(i.cast_unsigned())
    }
}

/// Read the `ob_fval` field of a float object. Valid for float and its
/// subclasses, which share the `PyFloatObject` layout.
#[inline]
pub unsafe fn float_value(o: *mut PyObject) -> f64 {
    unsafe { (*o.cast::<PyFloatObject>()).ob_fval }
}
