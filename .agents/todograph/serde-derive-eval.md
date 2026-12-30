---
id: serde-derive-eval
description: Evaluate whether a custom derive beats serde derive enough to justify maintenance; measure first
status: done
priority: 2
type: task
tags: [serde, perf]
created_at: 2026-12-29T13:10:48.823483013Z
updated_at: 2026-12-29T16:58:12.36834618Z
done_at: 2026-12-29T16:58:12.36834618Z
---
Typed parsing and serialization currently use derived serde impls; serde dispatch and field matching likely dominate the typed benches.

Current state: completed; decision recorded in AGENTS.md: serde derives stay the canonical typed path, and a custom derive is deferred until an opt-in non-serde fast trait/API can show a confirmed >=10% A/B wall win.

Completed: read-only evaluation measured derived `TypedDoc` parse at 16.56M Ir / 868 us. Hand-written serde impls measured +2.1% Ir / +2.36% wall, and a direct-internal `FastDe` ceiling reached 15.75M Ir (-4.9%, wall -5.25% +/-0.39%, confirmed -5.96%), leaving ~5% practical parse headroom. Serialize serde glue is ~24% Ir, but direct writer A/B wall regressed +10.5% because the writer critical path dominates; a generic `StructCompound` patch cut Ir by 27.8% with wall -0.97% [+/-0.81%], inconclusive. Next slice: none.
