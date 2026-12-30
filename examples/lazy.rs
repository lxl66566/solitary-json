//! Read fields from a strict JSON config without building a DOM.
//!
//! `get` and `get_slice` validate the whole document first, then return a
//! `LazyValue` borrowing the selected source slice; missing paths return
//! `Ok(None)`.
//!
//! Usage: `cargo run --example lazy -- [config.json]`
//! (without a path, queries the embedded sample)

use std::{env, fs};

const SAMPLE: &str = r#"{
  "server": {
    "host": "0.0.0.0",
    "port": 8080,
    "timeout_ms": 30000
  },
  "features": ["cache", "gzip"],
  "limits": { "ratio": 0.75 },
  "fallback": null
}"#;

fn main() {
    let (path, text) = match env::args().nth(1) {
        Some(path) => {
            let text = fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {path}: {e}"));
            (Some(path), text)
        },
        None => (None, SAMPLE.to_string()),
    };

    let host = solitary_json::get(&text, &["server", "host"])
        .expect("config must be strict JSON")
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_else(|| "127.0.0.1".to_owned());
    let port = solitary_json::get_slice(text.as_bytes(), &["server", "port"])
        .expect("config must be strict JSON")
        .and_then(|value| value.as_u64())
        .unwrap_or(80);
    println!("serving on {host}:{port}");

    if let Some(feature) =
        solitary_json::get(&text, &["features", "1"]).expect("config must be strict JSON")
    {
        println!("secondary feature: {feature}");
    }
    if let Some(limits) =
        solitary_json::get(&text, &["limits"]).expect("config must be strict JSON")
    {
        println!("limits: {limits} (raw: {})", limits.raw());
    }

    match path {
        Some(path) => println!("loaded {path}"),
        None => println!("using embedded sample"),
    }
}
