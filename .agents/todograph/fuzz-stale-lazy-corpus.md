---
id: fuzz-stale-lazy-corpus
description: Remove untracked fuzz/corpus/lazy_parity and fuzz/artifacts/lazy_parity left over from the abandoned lazy parity target
status: open
priority: 3
type: task
tags: [fuzz]
created_at: 2026-12-31T16:58:35.304041081Z
updated_at: 2026-12-31T16:58:35.304041081Z
---
The lazy parity fuzz target was never landed in fuzz/Cargo.toml, but 446MiB of corpus and 4 crash artifacts remain on disk. Delete the two directories.