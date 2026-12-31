# Python extension

`crates/solitary-json-python` builds a CPython extension module (`python/solitary_json`) with `loads`, `dumps`, `dumps_pretty`, and `dumps_bytes`. Build with `python3 python/build_ext.py`; test with `PYTHONPATH=python python3 -m unittest discover -s python/tests`. On Windows the extension links the interpreter's import library (`<prefix>/libs/pythonXY.lib`) through the root crate's build script; `build_ext.py` passes the invoking interpreter via `PYTHON`, and bare cargo builds probe `PYTHON` or `PATH`, so the extension must load into the same interpreter it was linked against.

- `loads` accepts `str` or contiguous bytes-like objects and returns Python objects directly. Integers outside `u64`/`i64` are created as exact Python `int`s; float literals follow the crate's correctly rounded `f64` rules and overflow raises `JSONDecodeError`.
- `dumps` emits compact JSON text, `dumps_pretty` emits the crate pretty layout, and `dumps_bytes` returns compact UTF-8 bytes. Dict keys accept `str`, `bool`, `int`, finite `float`, and `None`; other keys raise `TypeError`, non-finite float keys raise `ValueError`.
- Non-finite float values serialize as `null`; cycles raise `ValueError`; unsupported objects raise `TypeError`; deep user objects raise `RecursionError` past `2 * MAX_DEPTH`.
- Parse errors raise `solitary_json.JSONDecodeError` (subclass of `ValueError`) whose message carries line, column, and byte offset.
- Floats format through `zmij`, so exponent text may differ from Python `repr` (`1e-6` instead of `1e-06`); both are valid JSON with the same value.
