---
id: compact-dom-arena-experiment
description: Evaluate arena or small-buffer DOM storage for arrays and escaped strings after compact Map landing
status: done
priority: 3
type: task
tags: [dom, perf]
created_at: 2026-12-29T13:10:48.827128321Z
updated_at: 2026-12-29T17:54:11.026892081Z
done_at: 2026-12-29T17:53:57.447355091Z
---
Map compaction landed: `Value` and `Map` are 32 and 24 bytes on 64-bit with the small-object linear representation up to 9 members and boxed `IndexMap` for larger objects using the zero-sized `MapBuildHasher`, reducing per-object hasher overhead.

Current state: completed; read-only evaluation measured four storage prototypes against the current `Value` API and the decision is recorded in AGENTS.md. Next slice: none.

Completed: a compact scalar-inline array enum kept `Value` at 32 bytes and cut `canada` parse+drop Ir 27.6%, parse allocations from 56,051 to 534 and lifted solo parse throughput 38.7%, but broke array construction, pattern matching, `as_array` slice access, `as_array_mut` and `Index` at 53 call sites and raised DOM and serde serializer Ir 2-4%. Boxed `Box<[Value]>` arrays and smaller initial array capacities regressed. A thread-local buffer pool cut parse+drop Ir 10% on citm_catalog, canada and mixed, but a custom `Drop` breaks owned destructuring (E0509), retains emptied allocations per thread and regressed canada solo wall 11.5%. General inline storage is impossible for recursive `Value` without boxing, and an arena needs a new owning `Document`. Decision: keep `Value::Array(Vec<Value>)` with 32/24-byte `Value`/`Map`; revisit only as a new owning `Document` or compact view API under an explicit API decision.

Earlier slices landed stage-2 fast paths and growth heuristics, the zero-DOM `get`/`get_slice` API, and the Map convenience APIs without changing layout.
