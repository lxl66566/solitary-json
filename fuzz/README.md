# Fuzzing

Run a target: `cargo fuzz run <target> -- -dict=fuzz/dict/json.dict -timeout=5 -max_total_time=60`.

Long campaigns use `fuzz/run-fuzz.sh` instead: it runs a target with parallel workers for a wall-clock budget and journals progress, so the campaign survives stops and restarts — to fix a crash, for example — without exceeding the total budget. It validates the target and numeric arguments, and exits nonzero if a worker fails.

```sh
fuzz/run-fuzz.sh parse 6 18000 &          # target, workers, budget seconds
FUZZ_BUDGET=18000 fuzz/status.sh          # per-target workers/execs/cov/budget/artifacts
```

Stop a generation with `kill -TERM <run-fuzz.sh pid>` (elapsed time is still journaled); rerun the script to spend the remaining budget. Crash, timeout and OOM artifacts land in `fuzz/artifacts/<target>/`. `fuzz/journal.tsv`, `fuzz/logs/` and `fuzz/.runs/` are campaign state, not seeds.

The dictionary targets the strict RFC 8259 grammar: structural tokens, string escapes, surrogate pairs, and number edge cases, including malformed spellings, non-finite literals and lone surrogates that the parser must reject. Hand-written seeds live in `fuzz/corpus/<target>/seed*` and are valid strict JSON; fuzzer-grown inputs and artifacts are gitignored. After a campaign, clean generated state (build output, logs, journal, artifacts, fuzzer-grown corpus entries) with `git clean -fdX fuzz/`, which keeps the checked-in `seed*` files.

Targets:

- `parse`: `from_slice` must never panic; compact and pretty serialization of a parsed DOM must reparse to an equal DOM (non-finite floats normalize to `null`); `Display` must match `to_string`, `{:#}` must match `to_string_pretty`, `to_vec`/`to_vec_pretty` must match the text forms; output must be valid UTF-8 and, within serde_json's recursion limit, accepted inputs and serialized outputs must be accepted by `serde_json` (when `serde_json::Value` rejects an accepted input, `serde_json`'s syntax-only `IgnoredAny` walk must accept it because `serde_json`'s non-correctly-rounded f64 conversion rejects finite literals just below `f64::MAX`).
- `de_dom_parity`: the typed (serde) walk (`de::from_str::<Value>`) and the DOM walk (`from_str`) must agree on valid UTF-8 input — equal DOMs on success (member order included) and matching rejection on failure. Error classification is not compared: the DOM path validates all strings across the whole input before parsing the root, so multi-defect inputs can report a different error than the streaming serde path.
- `typed_shapes`: fixed Rust shapes (`struct` with skipped/defaulted fields, `Vec<Option<u8>>`, `HashMap` with `String`, `Cow<str>`, `bool`, `char`, integer, unit-enum, newtype and float keys, a tuple, an enum, `i128`, `u128`, `f32`, borrowed `Cow` fields) driving the typed surface that `deserialize_any` never reaches. Errors are expected and ignored; only panics and hangs are bugs.
- `serde_roundtrip`: for every parsed DOM, the root serializer and the serde serializer must emit identical compact and pretty bytes (text and `to_vec` forms), and reparsing the output must yield an equal DOM; arbitrary bytes passed to `from_slice` must never panic.

The recursive serde targets (`de_dom_parity`, `typed_shapes`, `serde_roundtrip`) skip inputs nested deeper than 200 containers before entering recursive serde code (`serde_roundtrip` still runs the iterative `from_slice` parse first): the serde walk and serializer recurse through visitor frames and would overflow the fuzz runner's 8 MiB stack by design near `MAX_DEPTH`.

## Campaign notes

Latest campaign (2026-12-29 UTC, commit 07d58a1): all four targets concurrently, 6 workers x 180 s budget each, the 73-entry dictionary loaded by every worker, 26.93M total executions, zero artifacts and zero worker failures. Per target (total execs / max cov / max ft): parse 5.65M / 6674 / 45348, de_dom_parity 8.55M / 3256 / 31218, typed_shapes 4.51M / 7382 / 42040, serde_roundtrip 8.23M / 4883 / 35338. Checked-in seeds include a 16-member object with an escaped duplicate key and a repeated key across the small-to-large `Map` spill, and 1024-container array and object documents in the `parse` corpus.

Windows note: with `-Zsanitizer=address` the fuzz binary loads `clang_rt.asan_dynamic-x86_64.dll` from the MSVC installation at runtime; if it is not on `PATH` the process dies with `STATUS_DLL_NOT_FOUND`. Prepend `C:\Program Files\Microsoft Visual Studio\2022\<edition>\VC\Tools\MSVC\<version>\bin\Hostx64\x64` to `PATH` before `cargo fuzz run`.
