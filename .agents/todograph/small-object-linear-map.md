---
id: small-object-linear-map
description: Evaluate a small-object linear or inline Map mode; measure object-heavy parse and serialize before changing layout
status: done
priority: 2
type: task
tags: [dom, perf]
created_at: 2026-12-29T15:01:09.293194766Z
updated_at: 2026-12-29T16:31:24.638581896Z
done_at: 2026-12-29T16:31:24.638581896Z
---
Current state: completed; `Map` stores up to 9 members in `Small(Vec<(Str, Value)>)` with linear lookup/insert and spills to `Large(Box<IndexMap<Str, Value, MapBuildHasher>>)`, keeping `Map` at 24 bytes and `Value` at 32 bytes on 64-bit.

Completed: the inherent API replaces the `IndexMap` deref, `reserve`/`insert`/`Extend` handle the small-to-large transition, and duplicate-key, insertion-order, cross-representation equality, iterator, serde, and capacity invariants are covered in tests/map_api.rs and tests/serialize.rs; serializer object paths were updated in src/dom_ser/. Next slice: none.