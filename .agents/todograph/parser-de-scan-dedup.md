---
id: parser-de-scan-dedup
description: Review duplicated number and string scanning across src/parser, src/de/, and src/lazy/ and unify shared kernels where profitable
status: done
priority: 2
type: task
tags: [maintainability, perf]
created_at: 2026-12-29T13:10:48.822073146Z
updated_at: 2026-12-29T17:53:55.03866257Z
done_at: 2026-12-29T16:58:09.203600257Z
---
Current state: completed; typed serde parse improved ~5% with all tests passing. `src/de/` removed the 32-byte `ParsedNumber` struct, inlined the hot number/string scanners, and reused `parser::stage2::str_slice`; the specialized number and string scanners stay local with rationale documented in `src/de/`: `parser::number::parse_prefix` reuse regressed throughput and eagerly rounds floats and collapses integers beyond `u64`/`i64` to `f64` (serde targets and keys need exact `i128`/`u128` and skipped values stay unrounded), while `stage2::parse_string_spanned` is coupled to stage-1 span cursors and returns no end offset.

Completed: `src/lazy/` already reuses the parser stage-1 index, number parser, and stage-2 string spans; further deduplication in `src/de/` was deferred and split: shared string primitives landed in eaafb2f (`parser-scan-primitives`), and the remaining number primitive is tracked by `number-scan-primitive`. Next slice: none.
