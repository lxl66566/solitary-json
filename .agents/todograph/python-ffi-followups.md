---
id: python-ffi-followups
description: "Python extension follow-ups: free-threaded CPython, Windows linking, GIL release, wheel packaging"
status: open
priority: 3
type: task
tags: [python, ffi]
created_at: 2026-12-31T07:52:08.565619788Z
updated_at: 2026-12-31T07:52:08.565619788Z
---
Current extension targets CPython 3.10+ GIL builds on Linux and macOS. Next slices: validate behavior and refcount paths on free-threaded CPython 3.13+/3.14t, add Windows link flags, evaluate releasing the GIL around stage-1 index building plus tape replay, and add maturin/pyproject packaging with wheels.