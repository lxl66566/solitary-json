---
id: map-growth-reserve-tuning
description: Tune parser object growth and small-map spill reserves for 10-24 member objects
status: done
priority: 3
type: task
tags: [dom, perf]
created_at: 2026-12-29T16:31:24.649843937Z
updated_at: 2026-12-29T17:17:41.523411178Z
done_at: 2026-12-29T17:16:49.447683012Z
---
Current state: completed; `Map::insert` is inline with short-key byte comparison and direct spare-capacity writes, while growth and spill paths stay outlined. `with_capacity` keeps 0..=3 exact and reserves the full 9-entry linear block for 4..=9; `reserve` raises a partial small map to at least `min(len + additional, 9)` capped at 9 covering existing members, and small-to-large spills allocate `max(len + additional, 14)` with `MIN_LARGE_CAPACITY = 14`.

Completed: measured parse instruction counts improved about 10% on twitter, 8.4% on citm_catalog, and 7% on mixed; citm_catalog +13% and twitter +5.5% wall deltas are dominated by per-build layout rolls, so instruction counts are the signal. Parser objects still start at 9 entries through `with_capacity(4)` and `grow_object_map` reserves `len * 7`, so the 10th member spills to a 72-entry map; the spill-cap follow-up is tracked by `stage2-map-spill-cap`. Next slice: none.
