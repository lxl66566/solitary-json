---
id: lazy-lookup-api-eval
description: Add zero-DOM get/get_slice point lookup API and document its contract
status: done
priority: 2
type: task
tags: [api, perf]
created_at: 2026-12-29T13:10:48.825902284Z
updated_at: 2026-12-29T16:11:21.991338138Z
done_at: 2026-12-29T16:11:21.991338138Z
---
Current state: completed; `get`/`get_slice` and `LazyValue` are exported at the crate root and documented in README/AGENTS.md, with differential, duplicate-key, error-parity, depth, and mutation tests in tests/lazy.rs.

Completed: whole-document validation over the stage-1 index matches `from_str` errors in kind/offset/line/column, path segments use decoded object keys and canonical decimal array indices, duplicate keys resolve to the last value, and `LazyValue` exposes `raw()`, kind predicates, scalar accessors, and `Display`. Next slice: none.