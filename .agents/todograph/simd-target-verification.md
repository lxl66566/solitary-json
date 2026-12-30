---
id: simd-target-verification
description: Verify NEON and WASM SIMD128 kernels build, pass tests, and match scalar output on real targets
status: done
priority: 1
type: task
tags: [simd, platform]
created_at: 2026-12-29T13:10:48.820565843Z
updated_at: 2026-12-29T16:58:17.204534203Z
done_at: 2026-12-29T16:31:24.641425497Z
---
Current state: completed; cross-target verification passed without source changes. aarch64 glibc and musl, wasm32 scalar and +simd128, and s390x big-endian scalar builds compile; the WASM runtime parity harness matched scalar output and native tests including dev-dependencies pass.

Completed: parser, serializer, de fast paths, and the zero-DOM `get`/`get_slice` path use the same SIMD kernels; the later parser stage-1 clean-string fast path adds mask and span parity tests across all available SIMD levels. Next slice: none.
