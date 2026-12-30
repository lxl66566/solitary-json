---
id: fuzz-long-campaigns
description: Run longer libFuzzer campaigns across all four targets and refresh the fuzz README campaign notes
status: done
priority: 2
type: task
tags: [fuzz, quality]
created_at: 2026-12-29T13:10:48.824691917Z
updated_at: 2026-12-29T17:54:11.028963756Z
done_at: 2026-12-29T17:53:57.447610879Z
---
The strict-JSON rewrite introduced new parser, serde, and serializer paths; only short fuzz runs have covered them, and the number, stage-1/stage-2, de scanner, small/large Map, and zero-DOM lookup fast paths added more surface.

Current state: completed; the four-target long campaign ran across parse, de_dom_parity, typed_shapes and serde_roundtrip. Next slice: none.

Completed: 26.93M total executions (6 workers x 180 s per target, 73-entry dictionary) with zero artifacts and zero worker failures; fuzz/README.md records per-target exec/cov/ft counts and checked-in seeds cover a 16-member object with an escaped duplicate key, repeated keys across the small-to-large Map spill, and 1024-container array and object documents.
