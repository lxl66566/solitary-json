---
id: number-scan-primitive
description: Expose end-offset parser number scan primitive with exact wide integers and lazy float rounding for de
status: done
priority: 3
type: task
deps: [parser-scan-primitives]
tags: [maintainability, perf]
created_at: 2026-12-29T17:53:42.098967734Z
updated_at: 2026-12-29T18:53:45.911955835Z
done_at: 2026-12-29T18:53:45.911955835Z
---
Current state: completed; `parser::number` exposes token-level `scan` returning `ScannedNumber { end, kind }` and `scan_kind` writing the end through an out parameter for serde target dispatch, preserving exact `U64`/`I64`, decoding wide integers on demand through `u128`/`i128`, deferring float conversion to `to_f64`/`to_f32` with packed `FloatParts` fallback, and monomorphizing scan exits through output sinks. `src/de/` adopts the shared number and string scanners and removed its local number/string scanners and tables.

Completed: DOM parse Ir changes are canada -3.4%, citm_catalog -2.5%, mixed -2.1%, twitter -1.1%, and serde typed parse Ir -1.2%. Review found no logic bugs; coverage lives in tests/number_primitive.rs, tests/number_review.rs, tests/scan_primitives.rs, and tests/de_parity.rs. Next slice: none.
