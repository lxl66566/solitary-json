//! Link directives for the CPython C API when the `python` feature is on.

use std::{path::PathBuf, process::Command};

fn main() {
    if std::env::var_os("CARGO_FEATURE_PYTHON").is_none() {
        return;
    }
    // Other platforms resolve the symbols from the interpreter at load time;
    // the extension build script handles macOS's stricter linker.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        link_python_import_lib();
    }
}

/// Emits link directives binding the `pythonXY` alias (`pyext::ffi`'s `link`
/// attribute) to the interpreter's import library, `<prefix>/libs/pythonXY.lib`.
/// MSVC link.exe resolves data imports only through dllimport references, so
/// the extension must link the interpreter it will be loaded into. `PYTHON`
/// overrides interpreter discovery.
fn link_python_import_lib() {
    const QUERY: &str = r#"
import os, sys, sysconfig

dirs = [
    sysconfig.get_config_var("LIBDIR") or "",
    os.path.join(sys.base_prefix, "libs"),
]
stems = []
dll = sysconfig.get_config_var("LDLIBRARY") or ""
if dll.lower().endswith(".dll"):
    stems.append(dll[:-4])
stems.append("python%d%d" % sys.version_info[:2])
for dir in dirs:
    for stem in stems:
        lib = os.path.join(dir, stem + ".lib")
        if os.path.isfile(lib):
            print(dir)
            print(stem)
            print(lib)
            sys.exit(0)
print("no python import library in: " + ", ".join(d for d in dirs if d), file=sys.stderr)
sys.exit(1)
"#;

    println!("cargo:rerun-if-env-changed=PYTHON");
    let interpreter = std::env::var_os("PYTHON")
        .map(PathBuf::from)
        .or_else(find_interpreter)
        .unwrap_or_else(|| panic!("no CPython interpreter found; set PYTHON"));
    let output = Command::new(&interpreter)
        .args(["-X", "utf8", "-c", QUERY])
        .output()
        .unwrap_or_else(|e| panic!("failed to run {}: {e}", interpreter.display()));
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut lines = stdout.lines();
    if let (Some(dir), Some(stem), Some(lib)) = (lines.next(), lines.next(), lines.next()) {
        println!("cargo:rustc-link-search=native={dir}");
        println!("cargo:rustc-link-lib=pythonXY:{stem}");
        println!("cargo:rerun-if-changed={lib}");
    } else {
        panic!("{} did not report an import library", interpreter.display());
    }
}

/// PATH lookup for the build host. The probe runs a real `-c` command so the
/// Microsoft Store `python` stub is rejected instead of hanging the build.
fn find_interpreter() -> Option<PathBuf> {
    let names: &[&str] = if cfg!(windows) {
        &["python", "python3", "py"]
    } else {
        &["python3", "python"]
    };
    names
        .iter()
        .copied()
        .find(|name| {
            Command::new(name)
                .args(["-X", "utf8", "-c", "import sysconfig"])
                .output()
                .is_ok_and(|output| output.status.success())
        })
        .map(PathBuf::from)
}
