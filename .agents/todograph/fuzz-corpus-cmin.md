---
id: fuzz-corpus-cmin
description: Run cargo fuzz cmin on all four target corpora to dedupe units added by parallel-worker campaigns
status: open
priority: 2
type: task
tags: [fuzz]
created_at: 2026-12-31T16:58:35.300050618Z
updated_at: 2026-12-31T16:58:35.300050618Z
---
Parallel libFuzzer workers each save their own new units, so a 30-minute 8-worker campaign roughly doubled corpus sizes (parse 915MiB, de_dom_parity 974MiB, typed_shapes 790MiB, serde_roundtrip 631MiB; 3.7GiB total). A cmin pass keeps corpus dirs and fuzz startup times bounded.