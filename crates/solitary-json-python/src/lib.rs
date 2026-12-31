//! CPython extension entry point for `solitary_json._solitary_json`.

use core::ffi::c_void;

#[unsafe(no_mangle)]
pub extern "C" fn PyInit__solitary_json() -> *mut c_void {
    // SAFETY: CPython calls `PyInit_*` with the GIL held during import.
    unsafe { solitary_json::pyext::init_module() }
}
