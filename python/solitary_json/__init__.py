"""Strict RFC 8259 JSON with a SIMD-accelerated Rust core.

`loads` builds Python objects directly from the parser; `dumps` walks Python
objects with the same compact/pretty writer core used by the Rust API.
"""

from ._solitary_json import JSONDecodeError, dumps, dumps_bytes, dumps_pretty, loads

__all__ = ["JSONDecodeError", "loads", "dumps", "dumps_pretty", "dumps_bytes"]
