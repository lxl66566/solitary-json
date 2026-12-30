---
id: shared-core-crate-eval
description: Evaluate extracting common SIMD/scan/number/serializer kernels into a crate shared with simd-json5; assess no-LTO inlining regression
status: done
priority: 3
type: task
tags: [maintainability, perf, api]
created_at: 2026-12-29T19:31:27.303135333Z
updated_at: 2026-12-30T03:31:21.337112695Z
done_at: 2026-12-30T03:31:21.337112695Z
---
Current state: completed; shared-kernel inventory and a minimal shared-crate prototype were measured on both crates.

Completed: a scratch `json-kernels` crate extracted the duplicated escape tables/helpers and generic SIMD helpers (`eq_mask16`, `le_mask16`, `load_native`, `load16`, `load64`, `tables_native`, `odd_backslash_ends`) into `#[inline]`/`#[inline(always)]` generic boundaries and was wired into scratch copies of both `solitary-json` and `simd-json5`. Callgrind Ir per call matched baseline within 0.01% for `canada.json`, `mixed.json`, typed parse, and `canada.json` serialization under `lto = "off"` and `lto = "thin"`; inline generic boundaries preserve no-LTO codegen. Inventory found exact low-level helper overlap, but the parser grammars (strict JSON versus JSON5 comments/identifiers/numbers/quotes/escapes), clean-string stage-1 fast paths, number rounding engines, writer policies, DOM/Map types, and error types have diverged; only `src/parser/simd/` generic helpers, writer escape tables/SWAR predicates, and tiny digit helpers overlap. Decision: do not extract a shared crate for the current helper overlap; revisit only if a larger writer or number core converges behind a shared trait or a new shared repository is justified.

Next slice: none.
