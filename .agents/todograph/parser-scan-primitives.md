---
id: parser-scan-primitives
description: Expose end-offset parser string scan primitives and adopt them in the de scanner
status: done
priority: 3
type: task
deps: [parser-de-scan-dedup]
tags: [maintainability, perf]
created_at: 2026-12-29T16:58:12.364732904Z
updated_at: 2026-12-29T18:53:45.92027188Z
done_at: 2026-12-29T17:53:42.098967734Z
---
Current state: completed string scope; `parser::scan` holds the shared end-offset string scanning, validation-only scanning, dirty-span decoding and strict escape handling, and `src/de/`/`src/parser/stage2/` adopt it (eaafb2f), with coverage in `tests/scan_primitives.rs`. The number primitive remains tracked by `number-scan-primitive`. Next slice: none.

Completed: lazy lookup also reuses the shared string scanner for validation and fallback key decoding, with trailing-backslash-at-EOF errors aligned across DOM, serde de, and lazy paths.
