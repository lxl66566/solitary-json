//! Read, edit and write a strict JSON config file with the DOM API.
//!
//! `Value` borrows string data from the input text, so parsing allocates only
//! for strings that needed unescaping.
//!
//! Usage: `cargo run --example dom -- [config.json]`
//! (without a path, edits the embedded sample and prints the result)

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

    let mut config = solitary_json::from_str(&text).expect("config must be strict JSON");

    // Indexing yields Null for missing members instead of panicking, so a
    // partial config falls back to defaults naturally.
    let host = config["server"]["host"].as_str().unwrap_or("127.0.0.1");
    let port = config["server"]["port"].as_u64().unwrap_or(80);
    println!("serving on {host}:{port}");

    let root = config.as_object_mut().expect("config root is an object");
    if let Some(retries) = root
        .get_mut("server")
        .and_then(solitary_json::Value::as_object_mut)
    {
        retries.insert("retries".into(), 5u64.into());
    }
    if let Some(solitary_json::Value::Array(features)) = root.get_mut("features") {
        features.push("tls".into());
    }

    let out = solitary_json::to_string_pretty(&config);
    match path {
        Some(path) => fs::write(path, out).expect("write config"),
        None => println!("{out}"),
    }
}
