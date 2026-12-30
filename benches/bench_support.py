"""Paths, corpus names, and host metadata shared by the bench scripts."""

from __future__ import annotations

import platform
import subprocess
from collections.abc import Iterable
from pathlib import Path

REPO = Path(__file__).resolve().parents[1]
DATA = REPO / "benches" / "data"
RESULTS = REPO / "benches" / "results"

OURS = "solitary-json"

DOM_CORPORA = ["twitter.json", "citm_catalog.json", "canada.json", "mixed.json"]
TYPED_CORPUS = "typed.json"
ALL_CORPORA = [*DOM_CORPORA, TYPED_CORPUS]

# Engineering sample model strings reported by /proc/cpuinfo.
CPU_ALIASES = {
    "AMD Eng Sample: 100-000000870-32_Y": "AMD Ryzen 9 7945HX",
}


def base_environment() -> dict[str, str]:
    """CPU model, rustc version, and OS release for benchmark records."""
    cpu = platform.processor() or "unknown"
    if Path("/proc/cpuinfo").is_file():
        for line in Path("/proc/cpuinfo").read_text().splitlines():
            if line.startswith("model name"):
                cpu = line.split(":", 1)[1].strip()
                break
    cpu = CPU_ALIASES.get(cpu, cpu)
    rustc = subprocess.run(
        ["rustc", "--version"], capture_output=True, text=True, check=True
    ).stdout.strip()
    return {
        "cpu": cpu,
        "rustc": rustc,
        "os": f"{platform.system()} {platform.release()}",
    }


def corpus_sizes(corpora: Iterable[str] = ALL_CORPORA) -> dict[str, int]:
    """Byte sizes of corpus files that exist under benches/data."""
    return {
        name: (DATA / name).stat().st_size
        for name in corpora
        if (DATA / name).is_file()
    }
