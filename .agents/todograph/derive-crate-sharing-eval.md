---
id: derive-crate-sharing-eval
description: Assess whether a future custom derive/fast-trait layer could be shared with simd-json5 and whether a common proc-macro crate pays off
status: open
priority: 3
type: task
tags: [serde, api, maintainability]
created_at: 2026-12-29T19:31:27.305013817Z
updated_at: 2026-12-29T19:31:27.305013817Z
---
Current state: both crates currently use standard serde derives; `serde-derive-eval` deferred a custom derive for `solitary-json` (parse ceiling from bypassing serde ~5%, serialize glue does not shorten the writer critical path; revisit only with an opt-in non-serde fast trait/API and confirmed >=10% wall win). `simd-json5` still uses serde derives as well.

Sharing options if derive work is revisited:
- Shared proc-macro crate generating impls against a shared public fast trait/visitor API implemented by both deserializers/serializers; one macro for attribute/borrow/enum/map/error coverage, two thin runtime crates.
- Share only generic field-name matching/struct visitor codegen while keeping separate parser traits; lower coupling but smaller benefit.
- Keep independent derives (or serde derive) if only one crate adopts a custom path.

Benefits/limits: shared maintenance and consistent attribute/error behavior; but macro expansion is tightly coupled to deserializer internals, error types, JSON5 lazy/borrowed value semantics vs strict-JSON semantics, and serde compatibility expectations. A shared derive only makes sense after both crates agree on a stable fast-trait API and measurements show meaningful wall wins; otherwise proc-macro dependency/compile-time/attribute-coverage burden outweighs sharing.

Next slice: defer until a fast-trait/derive design is approved for at least one crate; then compare one shared derive crate vs per-crate thin macros with typed parse/serialize A/B wall and compile-time cost.
