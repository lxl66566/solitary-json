//! Shared corpus loading, bench id helpers, and the typed serde corpus schema.

use std::{fs, path::PathBuf};

use tourbillon::{BenchSpec, Throughput};

pub const DOM_CORPORA: [&str; 4] = [
    "twitter.json",
    "citm_catalog.json",
    "canada.json",
    "mixed.json",
];
#[cfg(feature = "serde")]
pub const TYPED_CORPUS: &str = "typed.json";
pub const OURS: &str = "solitary-json";

fn corpus(name: &str) -> String {
    let path: PathBuf = [env!("CARGO_MANIFEST_DIR"), "benches", "data", name]
        .iter()
        .collect();
    fs::read_to_string(path.as_path()).expect("corpus file must exist; see benches/data")
}

/// Read a corpus and leak it: the benchmark process is short-lived, and a
/// leaked `'static` slice lets the parsed DOMs borrow the corpus for the whole
/// run.
///
/// Corpora live outside the binary, so tourbillon's executable fingerprint does
/// not cover them. `report.py` and `ab.py` pass `--no-resume`; manual runs must
/// do the same after editing `benches/data`.
pub fn corpus_static(name: &str) -> &'static str {
    Box::leak(corpus(name).into_boxed_str())
}

pub fn id(op: &str, corpus: &str, implementation: &str) -> String {
    format!("{op}/{corpus}/{implementation}")
}

/// Group the spec by operation and declare the whole corpus as its
/// per-iteration throughput volume.
pub fn grouped(spec: BenchSpec, op: &str, bytes: usize) -> BenchSpec {
    spec.throughput(Throughput::BytesDecimal(bytes as u64))
        .group(op.split('/'))
}

/// sonic-rs selects its SIMD kernels at compile time: on x86_64 its AVX2 +
/// PCLMULQDQ path needs both target features (enabled by `-C target-cpu=native`
/// on capable hosts and by the native pass in `report.py`). Skip its rows when
/// the binary or host lacks them instead of measuring the scalar/SSE fallback.
#[cfg(target_arch = "x86_64")]
pub fn sonic_available() -> bool {
    cfg!(all(target_feature = "avx2", target_feature = "pclmulqdq"))
        && std::arch::is_x86_feature_detected!("avx2")
        && std::arch::is_x86_feature_detected!("pclmulqdq")
}

#[cfg(not(target_arch = "x86_64"))]
pub fn sonic_available() -> bool {
    true
}

/// Typed document used by the serde benchmarks, matching `benches/data/typed.json`.
#[cfg(feature = "serde")]
pub mod typed {
    use serde::{Deserialize, Serialize};

    #[derive(Debug, Clone, Serialize, Deserialize)]
    pub struct TypedDoc {
        pub version: u32,
        pub source: String,
        pub records: Vec<TypedRecord>,
    }

    #[derive(Debug, Clone, Serialize, Deserialize)]
    pub struct TypedRecord {
        pub id: u64,
        pub token: u64,
        pub delta: i64,
        pub active: bool,
        pub score: Option<f64>,
        pub name: String,
        pub tags: Vec<String>,
        pub meta: Meta,
        pub extra: Option<Extra>,
    }

    #[derive(Debug, Clone, Serialize, Deserialize)]
    pub struct Meta {
        pub count: u32,
        pub ratio: f64,
        pub flags: Vec<bool>,
        pub note: Option<String>,
    }

    #[derive(Debug, Clone, Serialize, Deserialize)]
    pub struct Extra {
        pub label: String,
        pub values: Vec<i64>,
        pub nested: Nested,
    }

    #[derive(Debug, Clone, Serialize, Deserialize)]
    pub struct Nested {
        pub x: i32,
        pub y: i32,
        pub enabled: Option<bool>,
    }
}
