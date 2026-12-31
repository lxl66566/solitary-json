fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        // Extension modules resolve CPython symbols from the interpreter;
        // the Windows import library is linked by the root crate's build
        // script when the `python` feature is enabled.
        println!("cargo:rustc-link-arg=-Wl,-undefined,dynamic_lookup");
    }
}
