# solitary-json

Agent policy for this repository.

## Scope and layout

- Strict RFC 8259 JSON only; reject JSON5/JSONC extensions (comments, trailing commas, single quotes, unquoted keys, hex numbers, non-finite literals). `serde_json` compatibility is not a goal; judge by RFC 8259 and these contracts. User usage lives in `skills/solitary-json/SKILL.md`.
- Code under `src/` (`lib.rs`, `value/`, `error.rs`, `parser/`, `dom_ser/`, `ser/`, `de/`, `lazy/`); tests `tests/`, benches `benches/`, fuzz `fuzz/`.

## Core contracts

- Numbers: integers fitting `u64` -> `U64`, negative fitting `i64` -> `I64`; wider integers and fraction/exponent -> correctly rounded `F64`; `-0` -> `I64(0)`, `-0.0`/`-0e0` keep `-0.0`. Overflow -> `InvalidNumber` at literal start; underflow accepted. `parser::number` shares scanning with deferred floats, on-demand `i128`/`u128`, and `fast_float2`-only cold floats (no std `dec2flt`); malformed numeric map keys are serde `invalid_value`.
- Strings: escape-free borrow as `Str::Static`; escapes make owned `Str::Dynamic`; invalid escapes/lone surrogates fail at backslash. Scanning/decoding is shared by stage 2, serde de, lazy via `parser::scan`.
- DOM: `Value` 32 B and `Map` 24 B on 64-bit; `Value::Array` is `Vec<Value>`. `Map` is linear up to 9 members then boxed `IndexMap` with zero-sized `MapBuildHasher` (`foldhash::fast`, process seed, non-crypto). Duplicates keep first position/last value; order is preserved, equality ignores order, large maps never downgrade; inherent API has entry views, removals, retain, stable `sort_keys`, iterators, conversions, serde impls; no `Deref`/`remove` alias; spills allocate at least `max(len + additional, 14)`.
- Depth: `MAX_DEPTH` = 1024 containers; 1025th -> `DepthLimitExceeded` at its opening offset. Stage 2, DOM serialization, `Value::into_owned` use heap stacks; recursive `Clone`/equality/`Drop`/serde serialization fit a 2 MiB debug stack at limit; serde de needs a larger stack near limit (tests use 64 MiB). Deeper hand-built values are caller's responsibility for recursive ops.
- Errors: `Error` boxes payload (`Result<u64, Error>` 16 B); `kind`/`offset`/`line`/`column` accessors preserve fields. Offsets point at escapes (backslash), unterminated strings (opening quote), numbers (literal start), trailing text, and invalid UTF-8 (`valid_up_to`). Located errors share out-of-line `Error::at`/`parser::error_at`; lazy hot loop uses `Error::at_inline`; serde errors locate at cursor; `Error::custom` is unlocated (`with_location` locates only unlocated custom errors).
- Trailing after root: unknown byte outside strings -> `Syntax("unexpected character")` at that byte (DOM/serde/lazy); otherwise `TrailingCharacters` at first extra byte; unterminated trailing string -> `UnterminatedString` at opening quote (DOM/lazy) or `TrailingCharacters` (serde). `from_slice` validates UTF-8; `from_str` receives valid UTF-8.

## Lazy lookup

- `get`/`get_slice` validate the whole document with an explicit stack and match `from_str`/`from_slice` errors even after the target; `get_slice` validates UTF-8. Empty path selects root; segments match decoded keys or canonical decimal indices (no leading zeros, fitting `usize`); missing/invalid/non-container steps -> `Ok(None)`; duplicates take last value. Validation fuses path selection and delegates only the `1e308` band to `number::parse_prefix`.
- `LazyValue` exposes `raw()`, `is_*`, `as_bool`/`as_i64`/`as_u64`/`as_f64`/`as_str`, `Display`, `Clone`, `Debug`; containers validate without materialization and expose no children; strings borrow unless escaped.

## Serde

- De: bytes targets accept string/array; keys are strings; bool keys accept `"true"`/`"false"`; numeric keys use strict full-string grammar (malformed/float-for-int/overflow -> `invalid_value`, `-0` -> zero). Integers exact through `i128`/`u128`; past 128 bits -> `InvalidNumber` at literal start; `deserialize_any`/`Value` narrow to `u64`/`i64` else `f64`. Floats round correctly (`f32` once), overflow -> `InvalidNumber`, underflow keeps sign. Compact scalar paths skip whitespace probes; cold errors stay `#[cold] #[inline(never)]`; number scans share `scan_number_at`.
- Ser: non-finite floats emit `null`; bytes emit byte array. Map keys are quoted strings (strings/chars/unit variants/bools/all integer widths/finite floats/transparent wrappers; non-finite float keys fail `float key must be finite`, others `key must be a string`). `SerializeMap` protocol violations error; length hints are advisory.
- Writers emit byte-identical compact/pretty JSON: 2-space indent, `": "` after keys, one item per line in non-empty containers, inline empty containers, no trailing newline; only mandatory escapes (`"`, `\`, controls below `0x20`); floats via `zmij`; `Display for Value` compact by default, pretty with `{:#}`.
- Writer invariants: `DIGITS4_LEAD` (40 KB, digit count high nibble) + `DIGITS4_PAD`; adaptive memos disable on unique-heavy probes; compact serde sequences defer `[` to first element; keys reserve `KEY_VALUE_SLACK`; `VecSink::grow` below 512 KiB 8x, larger 4x.
- Typed derive is canonical; custom derive/direct shortcuts deferred until opt-in non-serde API shows confirmed >=10% A/B wall win. Sharing kernels with `simd-json5` is deferred unless a larger shared core converges.

## Performance and fuzzing

- Optimize with `codegen-units = 1`; release keeps `lto = "thin"`. Root builds set `[profile.release.package.fearless_simd] opt-level = 0` (root-only compile tradeoff).
- No breaking public API changes. Callgrind Ir is truth; wall deltas carry ±5-15% layout rolls; attribute regressions with callgrind Ir and two independent `ab.py` runs; discount >4% single-run outliers.
- Bench targets `parse`/`serialize`: native corpora (`twitter`, `citm_catalog`, `canada`, `mixed`) and serde `typed.json` (`TypedDoc`); `asmjson` is parse-only; `sonic-rs` uses `-C target-cpu=native`.
- Corpora are runtime inputs; `--no-resume` is required after editing `benches/data`. `uv run benches/report.py --run --full` writes `benches/results/benchmarks.json` and renders `parse.svg`, `serialize.svg`, `serde.svg` under exclusive lock with timeout; A/B refs need tourbillon >=0.3.
- Fuzzing: `de_dom_parity` checks equal DOMs on success and mutual rejection on failure; error kinds may differ since DOM pre-validates strings while serde streams. Recursive serde targets skip depth >200 for the 8 MiB stack; `serde_roundtrip` runs `from_slice` first.
