---
id: lazy-unicode-decode-dedup
description: Expose shared pub(crate) decode_unicode/hex4 helpers in parser::scan and remove the duplicated lazy key-decoding copy
status: done
priority: 3
type: task
deps: [parser-scan-primitives]
tags: [maintainability]
created_at: 2026-12-29T19:09:07.147321069Z
updated_at: 2026-12-30T03:31:21.345568597Z
done_at: 2026-12-30T03:31:21.345568597Z
---
Current state: completed; `src/lazy/` uses the shared strict `\uXXXX` decoder from `parser::scan`.

Completed: `parser::scan::decode_unicode` and `hex4` are `pub(crate)`, and the duplicated `decode_unicode`, `hex4`, `HEX_DIGITS`, and `build_hex_digits` copy in `src/lazy/` was removed while preserving allocation-free escaped-key comparison and strict error kind/offset parity in `tests/lazy.rs` and `tests/error_consistency.rs`.

Next slice: none.
