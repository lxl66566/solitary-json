---
id: map-entry-removal-api
description: Evaluate entry, removal, and retain helpers for both Map representations without reintroducing Deref
status: done
priority: 3
type: task
tags: [api, dom]
created_at: 2026-12-29T16:31:24.648449934Z
updated_at: 2026-12-29T17:26:43.055616152Z
done_at: 2026-12-29T17:26:43.055616152Z
---
Current state: completed; `Map` exposes `get_key_value`/`get_key_value_mut`, `shift_remove`/`swap_remove`, `retain`/`retain_mut`, `sort_keys`, and `entry` (`MapEntry`, `OccupiedEntry`, `VacantEntry`) on both representations without reintroducing `Deref`. Large maps never downgrade to `Small` after removal or retain and keep capacity, small maps stay at most 9 members, and `Map`/`Value` remain 24/32 bytes. Next slice: none.

Completed: README.md and AGENTS.md document the new Map APIs, duplicate-key and insertion-order semantics, and no-downgrade/capacity behavior; tests/map_api.rs and tests/value_api.rs cover both representations.