//! Serialization benchmarks for strict RFC 8259 JSON.
//!
//! Two modes are measured in separate tourbillon group trees:
//!
//! - Native DOM (`serialize/{corpus}/{impl}`): each implementation serializes its own DOM through
//!   its canonical serializer. `asmjson` has no serializer API, so it only appears in the parse
//!   benches.
//! - Serde (`serialize/serde/typed.json/{impl}`): typed serialization of the shared
//!   [`common::typed::TypedDoc`] value, decoded once from `benches/data/typed.json` in each bench
//!   setup.

mod common;

use std::hint::black_box;

#[cfg(feature = "serde")]
use common::TYPED_CORPUS;
use common::{DOM_CORPORA, OURS, corpus_static, grouped, id, sonic_available};
use simd_json::prelude::Writable;
use tourbillon::{RegistryBuilder, bench_with_setup};

#[cfg(feature = "serde")]
fn typed_doc(text: &'static str) -> common::typed::TypedDoc {
    serde_json::from_str(text).unwrap()
}

fn parse_flexon(text: &'static str) -> flexon::Value<'static> {
    flexon::parse(text).unwrap()
}

fn register_dom(mut registry: RegistryBuilder, name: &str, text: &'static str) -> RegistryBuilder {
    let len = text.len();

    registry = registry.bench(grouped(
        bench_with_setup(
            &id("serialize", name, OURS),
            move || solitary_json::from_str(text).unwrap(),
            |value| {
                black_box(solitary_json::to_vec(value));
            },
        ),
        "serialize",
        len,
    ));

    registry = registry.bench(grouped(
        bench_with_setup(
            &id("serialize", name, "simd-json5"),
            move || simd_json5::from_str(text).unwrap(),
            |value| {
                black_box(simd_json5::to_vec(value));
            },
        ),
        "serialize",
        len,
    ));

    registry = registry.bench(grouped(
        bench_with_setup(
            &id("serialize", name, "flexon"),
            move || parse_flexon(text),
            |value| {
                black_box(flexon::to_vec(value).unwrap());
            },
        ),
        "serialize",
        len,
    ));

    if sonic_available() {
        registry = registry.bench(grouped(
            bench_with_setup(
                &id("serialize", name, "sonic-rs"),
                move || sonic_rs::from_str::<sonic_rs::Value>(text).unwrap(),
                |value| {
                    black_box(sonic_rs::to_vec(value).unwrap());
                },
            ),
            "serialize",
            len,
        ));
    }

    registry = registry.bench(grouped(
        bench_with_setup(
            &id("serialize", name, "serde_json"),
            move || serde_json::from_str::<serde_json::Value>(text).unwrap(),
            |value| {
                black_box(serde_json::to_vec(value).unwrap());
            },
        ),
        "serialize",
        len,
    ));

    registry = registry.bench(grouped(
        bench_with_setup(
            &id("serialize", name, "simd-json"),
            move || {
                // Leak once per setup: `bench_with_setup` needs a `'static` input
                // and simd-json borrows string data from the mutable bytes.
                let bytes: &'static mut [u8] =
                    Box::leak(text.as_bytes().to_vec().into_boxed_slice());
                simd_json::to_borrowed_value(bytes).unwrap()
            },
            |value| {
                black_box(value.encode());
            },
        ),
        "serialize",
        len,
    ));

    registry
}

#[cfg(feature = "serde")]
fn register_serde(mut registry: RegistryBuilder, text: &'static str) -> RegistryBuilder {
    let len = text.len();
    let op = "serialize/serde";

    registry = registry.bench(grouped(
        bench_with_setup(
            &id(op, TYPED_CORPUS, OURS),
            move || typed_doc(text),
            |doc| {
                black_box(solitary_json::ser::to_vec(doc).unwrap());
            },
        ),
        op,
        len,
    ));

    registry = registry.bench(grouped(
        bench_with_setup(
            &id(op, TYPED_CORPUS, "simd-json5"),
            move || typed_doc(text),
            |doc| {
                black_box(simd_json5::typed::to_vec(doc).unwrap());
            },
        ),
        op,
        len,
    ));

    registry = registry.bench(grouped(
        bench_with_setup(
            &id(op, TYPED_CORPUS, "flexon"),
            move || typed_doc(text),
            |doc| {
                black_box(flexon::to_vec(doc).unwrap());
            },
        ),
        op,
        len,
    ));

    registry = registry.bench(grouped(
        bench_with_setup(
            &id(op, TYPED_CORPUS, "serde_json"),
            move || typed_doc(text),
            |doc| {
                black_box(serde_json::to_vec(doc).unwrap());
            },
        ),
        op,
        len,
    ));

    registry = registry.bench(grouped(
        bench_with_setup(
            &id(op, TYPED_CORPUS, "simd-json"),
            move || typed_doc(text),
            |doc| {
                black_box(simd_json::to_vec(doc).unwrap());
            },
        ),
        op,
        len,
    ));

    if sonic_available() {
        registry = registry.bench(grouped(
            bench_with_setup(
                &id(op, TYPED_CORPUS, "sonic-rs"),
                move || typed_doc(text),
                |doc| {
                    black_box(sonic_rs::to_vec(doc).unwrap());
                },
            ),
            op,
            len,
        ));
    }

    // asmjson has no serializer API, so it appears only in the parse benches.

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
