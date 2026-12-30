---
id: msvc-debug-2mib-serde-stack
description: Shrink MSVC debug frames of the Value serde serialization path so MAX_DEPTH recursion fits a 2 MiB stack
status: open
priority: 2
type: task
tags: [platform, stack]
created_at: 2026-12-30T17:12:12.0862578Z
updated_at: 2026-12-30T17:12:12.0862578Z
---
Current state: on MSVC debug builds the serde DOM serialization chain (serialize_object -> Serializer::serialize_map -> MapCompound::serialize_key/write_key -> Str::serialize -> KeySerializer, plus serialize_value) uses about 2.5-3 MiB at MAX_DEPTH=1024, so tests/common/mod.rs gives Windows debug workers 4 MiB instead of the 2 MiB enforced on Linux. Release fits 2 MiB everywhere thanks to inlining.

Next slice: reduce per-level debug frame count or size on the DOM serde path (e.g. fold MapCompound::write_key into serialize_key/serialize_entry, trim temporaries), then drop the windows cfg in WORKER_STACK back to 2 MiB and update the AGENTS.md depth bullet and src/value/node.rs doc comment.