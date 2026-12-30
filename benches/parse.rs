//! Parse benchmarks for strict RFC 8259 JSON.
//!
//! Two modes are measured in separate tourbillon group trees:
//!
//! - Native DOM (`parse/{corpus}/{impl}`): each implementation parses one of the strict-JSON
//!   corpora into its own DOM type.
//! - Serde (`parse/serde/typed.json/{impl}`): typed deserialization into the shared
//!   [`common::typed::TypedDoc`] struct. `asmjson` runs two steps, DOM parse then
//!   `from_taperef<'_>`, because its serde layer consumes a `DomRef`; the combined cost is
//!   measured.
//!
//! `parse/slice/{corpus}/solitary-json` is a diagnostic for the whole-input
//! UTF-8 validation in `from_slice` versus `from_str`.

mod common;

use std::hint::black_box;

#[cfg(feature = "serde")]
use common::TYPED_CORPUS;
use common::{DOM_CORPORA, OURS, corpus_static, grouped, id, sonic_available};
use tourbillon::{RegistryBuilder, bench_fn, bench_with_setup_mut};

/// asmjson's hand-written assembly only builds with GNU as (unix) and its
/// SIMD path needs AVX-512BW on x86_64; its portable SWAR fallback is skipped
/// so the row measures the intended SIMD path.
#[cfg(all(unix, target_arch = "x86_64"))]
fn asmjson_available() -> bool {
    std::arch::is_x86_feature_detected!("avx512bw")
}

fn register_dom(mut registry: RegistryBuilder, name: &str, text: &'static str) -> RegistryBuilder {
    let bytes: &'static [u8] = text.as_bytes();
    let len = text.len();

    registry = registry.bench(grouped(
        bench_fn(&id("parse", name, OURS), move || {
            black_box(solitary_json::from_str(black_box(text)).unwrap());
        }),
        "parse",
        len,
    ));

    registry = registry.bench(grouped(
        bench_fn(&id("parse", name, "simd-json5"), move || {
            black_box(simd_json5::from_str(black_box(text)).unwrap());
        }),
        "parse",
        len,
    ));

    registry = registry.bench(grouped(
        bench_fn(&id("parse", name, "flexon"), move || {
            let value: flexon::Value<'_> = flexon::parse(black_box(text)).unwrap();
            black_box(value);
        }),
        "parse",
        len,
    ));

    #[cfg(all(unix, target_arch = "x86_64"))]
    if asmjson_available() {
        let parse = asmjson::dom_parser();
        registry = registry.bench(grouped(
            bench_fn(&id("parse", name, "asmjson"), move || {
                black_box(parse(black_box(text), None).unwrap());
            }),
            "parse",
            len,
        ));
    }

    if sonic_available() {
        registry = registry.bench(grouped(
            bench_fn(&id("parse", name, "sonic-rs"), move || {
                black_box(sonic_rs::from_str::<sonic_rs::Value>(black_box(text)).unwrap());
            }),
            "parse",
            len,
        ));
    }

    registry = registry.bench(grouped(
        bench_fn(&id("parse", name, "serde_json"), move || {
            black_box(serde_json::from_str::<serde_json::Value>(black_box(text)).unwrap());
        }),
        "parse",
        len,
    ));

    // simd-json mutates its input, so each execution receives a fresh copy;
    // the clone is inside the measured routine.
    registry = registry.bench(grouped(
        bench_with_setup_mut(
            &id("parse", name, "simd-json"),
            move || bytes.to_vec(),
            |mut data: Vec<u8>| {
                black_box(simd_json::to_borrowed_value(data.as_mut_slice()).unwrap());
            },
        ),
        "parse",
        len,
    ));

    registry = registry.bench(grouped(
        bench_fn(&id("parse/slice", name, OURS), move || {
            black_box(solitary_json::from_slice(black_box(bytes)).unwrap());
        }),
        "parse/slice",
        len,
    ));

    registry
}

#[cfg(feature = "serde")]
fn register_serde(mut registry: RegistryBuilder, text: &'static str) -> RegistryBuilder {
    use common::typed::TypedDoc;

    let bytes: &'static [u8] = text.as_bytes();
    let len = text.len();
    let op = "parse/serde";

    registry = registry.bench(grouped(
        bench_fn(&id(op, TYPED_CORPUS, OURS), move || {
            black_box(solitary_json::de::from_str::<TypedDoc>(black_box(text)).unwrap());
        }),
        op,
        len,
    ));

    registry = registry.bench(grouped(
        bench_fn(&id(op, TYPED_CORPUS, "simd-json5"), move || {
            black_box(simd_json5::de::from_str::<TypedDoc>(black_box(text)).unwrap());
        }),
        op,
        len,
    ));

    registry = registry.bench(grouped(
        bench_fn(&id(op, TYPED_CORPUS, "flexon"), move || {
            black_box(flexon::from_str::<TypedDoc>(black_box(text)).unwrap());
        }),
        op,
        len,
    ));

    registry = registry.bench(grouped(
        bench_fn(&id(op, TYPED_CORPUS, "serde_json"), move || {
            black_box(serde_json::from_str::<TypedDoc>(black_box(text)).unwrap());
        }),
        op,
        len,
    ));

    registry = registry.bench(grouped(
        bench_with_setup_mut(
            &id(op, TYPED_CORPUS, "simd-json"),
            move || bytes.to_vec(),
            |mut data: Vec<u8>| {
                black_box(simd_json::from_slice::<TypedDoc>(data.as_mut_slice()).unwrap());
            },
        ),
        op,
        len,
    ));

    if sonic_available() {
        registry = registry.bench(grouped(
            bench_fn(&id(op, TYPED_CORPUS, "sonic-rs"), move || {
                black_box(sonic_rs::from_str::<TypedDoc>(black_box(text)).unwrap());
            }),
            op,
            len,
        ));
    }

    #[cfg(all(unix, target_arch = "x86_64"))]
    if asmjson_available() {
        let parse = asmjson::dom_parser();
        registry = registry.bench(grouped(
            bench_fn(&id(op, TYPED_CORPUS, "asmjson"), move || {
                let dom = parse(black_box(text), None).unwrap();
                let root = dom.root().unwrap();
                black_box(asmjson::from_taperef::<TypedDoc>(root).unwrap());
            }),
            op,
            len,
        ));
    }

    registry
}

fn main() {
    let mut registry = RegistryBuilder::new();
    for name in DOM_CORPORA {
        let text = corpus_static(name);
        registry = register_dom(registry, name, text);
    }
    #[cfg(feature = "serde")]
    {
        let text = corpus_static(TYPED_CORPUS);
        registry = register_serde(registry, text);
    }
    tourbillon::main_with(registry);
}
