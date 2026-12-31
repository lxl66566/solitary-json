from typing import Any

class JSONDecodeError(ValueError):
    """Raised when the input is not strict RFC 8259 JSON."""

def loads(obj: str | bytes | bytearray | memoryview, /) -> Any:
    """Parse JSON from `str` or a contiguous bytes-like object."""

def dumps(obj: Any, /) -> str:
    """Serialize to compact JSON text."""

def dumps_pretty(obj: Any, /) -> str:
    """Serialize to two-space indented JSON text."""

def dumps_bytes(obj: Any, /) -> bytes:
    """Serialize to compact UTF-8 JSON bytes."""
