"""Compare `loads`/`dumps` against stdlib json on the Rust benchmark corpora."""

from __future__ import annotations

import json
import sys
import time
from collections.abc import Callable
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import solitary_json as sj  # noqa: E402

DATA = Path(__file__).resolve().parents[1] / "benches" / "data"
CORPORA = ["twitter.json", "citm_catalog.json", "canada.json", "mixed.json"]
ITERS = 9


def best(fn: Callable[[], object]) -> float:
    samples: list[float] = []
    for _ in range(ITERS):
        start = time.perf_counter()
        fn()
        samples.append(time.perf_counter() - start)
    return min(samples)


def main() -> None:
    for name in CORPORA:
        path = DATA / name
        if not path.is_file():
            continue
        text = path.read_text()
        obj = json.loads(text)
        loads_sj = best(lambda: sj.loads(text))
        loads_py = best(lambda: json.loads(text))
        dumps_sj = best(lambda: sj.dumps(obj))
        dumps_py = best(lambda: json.dumps(obj, separators=(",", ":"), ensure_ascii=False))
        print(
            f"{name:18} loads: sj={loads_sj * 1e3:6.2f}ms py={loads_py * 1e3:6.2f}ms"
            f" ({loads_py / loads_sj:4.2f}x)"
            f"  dumps: sj={dumps_sj * 1e3:6.2f}ms py={dumps_py * 1e3:6.2f}ms"
            f" ({dumps_py / dumps_sj:4.2f}x)"
        )


if __name__ == "__main__":
    main()
