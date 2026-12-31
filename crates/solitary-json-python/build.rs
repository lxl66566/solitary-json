fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        // Extension modules resolve CPython symbols from the interpreter.
        println!("cargo:rustc-link-arg=-Wl,-undefined,dynamic_lookup");
    }
}
