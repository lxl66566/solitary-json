---
name: solitary-json
description: User guide for solitary-json DOM parsing, Map, lazy lookup, serde, errors, and performance notes.
---

# solitary-json usage

Strict RFC 8259 JSON only. JSON5/JSONC extensions, non-finite number literals, comments, and trailing commas are rejected.

## DOM parsing and values

```rust
let value = solitary_json::from_str(r#"{"a":[1,2,3],"b":"text"}"#).unwrap();
assert_eq!(value["a"][1], solitary_json::Value::U64(2));

let value = solitary_json::from_slice(b"[true,null,1.5]").unwrap();
assert_eq!(value[2].as_f64(), Some(1.5));
```

`from_slice` validates the whole input as UTF-8 first. Escape-free strings borrow as `Str::Static`; escaped strings become owned `Str::Dynamic`. `Value::into_owned` detaches all borrows. Integer literals that fit `u64`/`i64` stay exact; wider integers and fraction or exponent literals become correctly rounded `F64`. Non-finite floats serialize as `null`.

Use `Value` accessors (`as_str`, `as_array`, `as_object`, `is_null`, ...), indexing by key or array index, or pattern matching on `Value::{Null, Bool, U64, I64, F64, Str, Array, Object}`. `take`/`into_owned` move values out when ownership is needed.

## Map

`Map` preserves insertion order and keeps up to nine members in a linear small representation; larger maps use a boxed `IndexMap` with the zero-sized non-cryptographic `MapBuildHasher`. Duplicate keys keep the first position and the last value; equality ignores order.

```rust
let mut map = solitary_json::Map::new();
map.insert("a".into(), solitary_json::Value::U64(1));
*map.entry("b".into()).or_insert(solitary_json::Value::Null) = solitary_json::Value::Bool(true);

let previous = map.insert("a".into(), solitary_json::Value::U64(2));
assert_eq!(previous, Some(solitary_json::Value::U64(1)));

assert_eq!(map.get("a"), Some(&solitary_json::Value::U64(2)));
assert_eq!(map.shift_remove("a"), Some(solitary_json::Value::U64(2)));
map.sort_keys();
```

Inherent methods cover creation/capacity, lookup/mutation, `entry` views, `shift_remove`/`swap_remove`, `retain`/`retain_mut`, stable `sort_keys`, iterators, and consuming conversions (`into_keys`, `into_values`, `into_boxed_slice`). Key lookup accepts `&str` through `Equivalent`/`Borrow`.

Entry views (`MapEntry`, `OccupiedEntry`, `VacantEntry`) support `key`, `or_insert`, `or_insert_with`, `or_insert_with_key`, `or_default`, `and_modify`, `get`, `get_mut`, `into_mut`, and `insert`. `shift_remove` preserves remaining order and `swap_remove` moves the last member into the removed slot. `sort_keys` is stable and lexicographic. Large maps never downgrade to the small representation; removal preserves capacity. `Map` implements `Index`/`IndexMut` by key or index, `IntoIterator`, `Extend`, `FromIterator`, `From<[(Str, Value); N]>`, `Default`, `Clone`, `Debug`, `PartialEq`, and serde `Serialize`/`Deserialize` with the `serde` feature.

## Lazy point lookup

```rust
let doc = r#"{"users":[{"name":"Ada"},{"name":"Lin"}]}"#;
let name = solitary_json::get(doc, &["users", "1", "name"]).unwrap().unwrap();
assert_eq!(name.as_str(), Some("Lin"));
assert_eq!(name.raw(), r#""Lin""#);
assert!(solitary_json::get(doc, &["users", "9", "name"]).unwrap().is_none());
```

`get` and `get_slice` validate the entire document with an explicit stack before returning, so malformed input or trailing characters still return the same error kind, offset, line and column as `from_str`/`from_slice`, even when the defect is after the selected value. `get_slice` validates UTF-8.

Path segments are decoded object keys, or canonical decimal array indices (`"0"`, digits only, no leading zeros, fitting `usize`). An empty path selects the root; missing keys, invalid or out-of-range indices, and non-container steps return `Ok(None)`. Duplicate keys resolve to the last value.

`LazyValue` exposes `raw()` (exact source slice without surrounding whitespace), `is_null`/`is_bool`/`is_number`/`is_str`/`is_array`/`is_object`, and `as_bool`/`as_i64`/`as_u64`/`as_f64`/`as_str`, plus `Display`, `Clone`, and `Debug`. Containers are validated without materialization and have no child accessors. Escape-free strings borrow; escaped strings own a decoded buffer.

## Serde

Enable the default `serde` feature for `Deserialize`/`Serialize` on `Value`/`Str`/`Map` and the typed `de`/`ser` modules:

```rust
#[derive(serde::Deserialize, serde::Serialize)]
struct Point { x: i64, y: i64 }

let p: Point = solitary_json::de::from_str(r#"{"x":1,"y":2}"#).unwrap();
let text = solitary_json::ser::to_string(&p).unwrap();
```

- Bytes targets accept a JSON string or array; escape-free strings borrow and escaped strings own their buffer.
- Map keys accept string-like targets; `bool` accepts `"true"`/`"false"`; numeric targets require strict full-string JSON number grammar (integer keys reject float spellings, `-0` narrows to zero, invalid keys report `invalid_value`).
- Integer targets are exact through `i128`/`u128`; literals past 128 bits are `InvalidNumber` at the literal start. `deserialize_any`/`Value` narrow to `u64`/`i64` and fall back to `f64`.
- Float targets round correctly (`f32` once directly from the spelling); overflow is `InvalidNumber` at the literal start, underflow preserves signed zero.
- Serialization emits strict JSON: non-finite floats become `null`, bytes become arrays of numbers, map keys are quoted strings (strings, chars, bools, finite floats, all integer widths, unit variants, and transparent wrappers). Non-finite float keys fail with `float key must be finite`; other invalid key types fail with `key must be a string`. Map protocol violations return errors; length hints are advisory.
- Compact and pretty writers are shared by DOM and serde and produce byte-identical output. Pretty uses two-space indent, `": "` after keys, one item per line in non-empty containers, inline empty containers, and no trailing newline. Strings escape only `"`, `\`, and controls below `0x20`. `Display for Value` uses compact JSON, and pretty JSON under `{:#}`.

## Errors and limits

`Error` has `kind()`, `offset()`, `line()`, and `column()`; `ErrorKind` distinguishes syntax, invalid UTF-8/numbers/escapes, depth limit, trailing characters, and custom errors. `Error::with_location` locates an unlocated custom error; `Error::custom` itself is unlocated. Invalid UTF-8 reports `InvalidUtf8` at `valid_up_to`; number errors point at the literal start; escape errors at the backslash; unterminated strings at the opening quote; trailing input at the first extra byte.

`MAX_DEPTH` (1024) bounds container nesting; the 1025th container fails with `DepthLimitExceeded` at its opening offset. Parsing, DOM serialization, and `Value::into_owned` are iterative. Recursive `Clone`, equality, `Drop`, and serde serialization fit a 2 MiB debug thread stack at `MAX_DEPTH`; serde deserialization near the limit needs a larger stack (tests use 64 MiB). Hand-built values deeper than `MAX_DEPTH` are the caller's responsibility for recursive operations.

## Build and performance notes

- Feature flags: `serde` is enabled by default; disable default features for a DOM-only build.
- `from_slice` pays whole-input UTF-8 validation; use `from_str` when input is already a validated `&str`.
- The serializer uses compact decimal tables and adaptive memos for repeated scalar spellings; floats format through `zmij`.
- Strict parsing is hardened by differential tests and fuzz targets under `fuzz/`; public APIs are safe Rust.
