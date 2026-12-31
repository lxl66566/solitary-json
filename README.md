# solitary-json

A fast, SIMD-accelerated strict RFC 8259 JSON parser and serializer for Rust, with optional serde support. Comments, trailing commas, single-quoted strings, unquoted keys, hexadecimal numbers and non-finite literals are rejected.

## Example

```rust
let value = solitary_json::from_str(r#"{"a":[1,2,3],"b":"text"}"#).unwrap();
assert_eq!(value["a"][1], solitary_json::Value::U64(2));

let mut object = solitary_json::Map::new();
object.insert("answer".into(), solitary_json::Value::U64(42));
let text = solitary_json::to_string(&solitary_json::Value::Object(object)); // {"answer":42}
```

Typed serde with the default `serde` feature:

```rust
#[derive(serde::Deserialize, serde::Serialize)]
struct Point {
    x: i64,
    y: i64,
}

let p: Point = solitary_json::de::from_str(r#"{"x":1,"y":2}"#).unwrap();
assert_eq!(solitary_json::ser::to_string(&p).unwrap(), r#"{"x":1,"y":2}"#);
```

Disable default features for a DOM-only build. More usage, including `Map` entries, lazy lookup, serde details and limits, lives in [skills/solitary-json/SKILL.md](skills/solitary-json/SKILL.md).

## Benchmarks

In the recorded benchmark run, `solitary-json` has the highest throughput in native serialization, typed deserialization, and typed serialization.

- Typed deserialization: 1.2–1.9x faster than every other implementation.
- Typed serialization: 2.8–3.5x faster than every other implementation.
- Native parse: 1.3–2.8x faster than `simd-json` and 2.0–4.7x faster than `serde_json`. `sonic-rs` (native build) and `asmjson` still parse faster, and `flexon` is faster only on `twitter.json`.
- Native serialization: 1.9–4.2x faster than `simd-json`.

Per-corpus values are in [`benches/results/benchmarks.json`](benches/results/benchmarks.json).

![Typed serde benchmarks](benches/results/serde.svg)

![Native parse benchmarks](benches/results/parse.svg)

![Native serialize benchmarks](benches/results/serialize.svg)
