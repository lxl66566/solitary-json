---
id: ci-python-extension
description: CI never links the CPython extension cdylib, so platform regressions like the Windows MSVC import-library break go unnoticed; add a build-and-test job
status: open
priority: 2
type: task
created_at: 2026-12-31T17:33:38.3457264Z
updated_at: 2026-12-31T17:33:38.3457264Z
---
Current state: CI runs cargo check/clippy/nextest with --all-features, which never links the cdylib; the Windows LNK2019 on data imports (PyTypeObject/PyExc statics) survived until a local build attempt. Next slice: add a CI job on windows-latest and ubuntu-latest (macos optional) running python python/build_ext.py and PYTHONPATH=python python -m unittest discover -s python/tests, keyed to the interpreter available on the runner.