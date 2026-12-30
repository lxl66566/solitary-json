---
id: stage2-map-spill-cap
description: Cap parser stage-2 object spill capacity at 40 using SMALL_MAP_LIMIT; measure parse instructions and memory
status: done
priority: 3
type: task
deps: [map-growth-reserve-tuning]
tags: [dom, perf]
created_at: 2026-12-29T17:16:53.407396707Z
updated_at: 2026-12-29T17:54:11.03060075Z
done_at: 2026-12-29T17:53:57.447752089Z
---
Current state: completed; `src/parser/stage2/` defines `SPILL_OBJECT_CAPACITY = 40` and `grow_object_map` reserves `40 - 9` entries at the `SMALL_MAP_LIMIT` small-to-large spill while larger maps keep 8x/16x/2x growth. Next slice: none.

Completed: the 9-to-spill transition no longer reserves 63 entries, so objects of 10-40 members allocate the capped spill target; `tests/stage2_review.rs` covers growth boundaries and mixed member runs.
