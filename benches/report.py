#!/usr/bin/env python3
# /// script
# requires-python = ">=3.11"
# dependencies = ["matplotlib"]
# ///
"""Collect tourbillon results into benches/results/ and render SVG charts.

Reads the run documents written to target/tourbillon/{parse,serialize}.json
by `cargo bench -p solitary-json-benches --bench <target> -- --json ...` and writes the JSON record
plus throughput charts for the README. Each bench target is a separate
executable with its own fingerprint, so each writes its own document. A
second pair of documents, `{parse,serialize}-native.json`, measures
`sonic-rs` compiled with `-C target-cpu=native`; only that row is recorded, as
`sonic-rs-native`. The default build skips `sonic-rs` on x86_64 because its
SIMD kernels need compile-time AVX2 + PCLMULQDQ target features, which
`-C target-cpu=native` enables on capable hosts. The record file has a fixed
name so the repo carries exactly one latest benchmark record.

Two benchmark modes are recorded in separate groups:

- Native DOM: `parse/{corpus}/{impl}` and `serialize/{corpus}/{impl}` over
  `twitter.json`, `citm_catalog.json`, `canada.json` and `mixed.json`.
- Serde: `parse/serde/typed.json/{impl}` and `serialize/serde/typed.json/{impl}`
  for typed deserialization/serialization of the shared struct.

`parse/slice/{corpus}/solitary-json` is collected as a diagnostic.

Throughput uses the median (robust against tail noise, matching ab.py); the
mean is kept in the record for reference.

Usage: uv run benches/report.py [--run] [--full] [--render-only]
       [--precision PCT] [--max-time DUR]

--run executes the benches first with a quick configuration (2% precision,
3 s cap per bench). --full measures with tighter settings (1% precision,
10 s cap); explicit --precision/--max-time values override either preset.
Both run every group; the record keeps the comparison groups plus the slice
diagnostic. The native sonic-rs documents are measured on each run with the
same precision and time cap, and both must be present when either is.

--render-only re-renders the SVG charts from the committed
benches/results/benchmarks.json record without reading run documents or
rewriting the record. Native DOM parse and serialize each render one
two-column chart; the two serde groups share one chart with two side-by-side
panels (parse and serialize).
"""

from __future__ import annotations

import argparse
import datetime as dt
import json
import math
import os
import subprocess
import sys
from pathlib import Path

import matplotlib

matplotlib.use("Agg")
import matplotlib.pyplot as plt
from matplotlib.patches import Patch
from matplotlib.ticker import FuncFormatter

from bench_support import (
    ALL_CORPORA,
    DATA,
    DOM_CORPORA,
    OURS,
    REPO,
    RESULTS,
    TYPED_CORPUS,
    base_environment,
    corpus_sizes,
)

RUN_DIR = REPO / "target" / "tourbillon"
RUN_JSON = {target: RUN_DIR / f"{target}.json" for target in ("parse", "serialize")}
NATIVE_RUN_JSON = {
    target: RUN_DIR / f"{target}-native.json" for target in ("parse", "serialize")
}
NATIVE_IMPL = "sonic-rs"
RECORD = RESULTS / "benchmarks.json"

OPS = {
    "parse": DOM_CORPORA,
    "serialize": DOM_CORPORA,
    "parse/serde": [TYPED_CORPUS],
    "serialize/serde": [TYPED_CORPUS],
}
IMPLS = [
    "solitary-json",
    "simd-json5",
    "flexon",
    "asmjson",
    "sonic-rs",
    "simd-json",
    "serde_json",
    "sonic-rs-native",
]
SIMD_IMPLS = {
    "simd-json5",
    "flexon",
    "asmjson",
    "sonic-rs",
    "simd-json",
    "sonic-rs-native",
}
DIAGNOSTIC_OPS = {"parse/slice"}

COLOR_OURS = "#d1495b"
COLOR_SIMD = "#3d6fb4"
COLOR_BASELINE = "#8a8f98"
COLOR_NATIVE = "#b9bec7"

ROW_HEIGHT_IN = 3.2
LEGEND_COLUMNS = 2
LEGEND_ROW_HEIGHT_IN = 0.19
LEGEND_PADDING_IN = 0.08
FOOTER_BOTTOM_IN = 0.10
FOOTER_HEIGHT_IN = 0.14
FOOTER_LEGEND_GAP_IN = 0.12
LEGEND_AXES_GAP_IN = 0.12
TICK_LABEL_SPACE_IN = 0.26
TOP_MARGIN_IN = 0.65
TITLE_TOP_GAP_IN = 0.12


def color(impl: str) -> str:
    if impl == OURS:
        return COLOR_OURS
    if impl.endswith("-native"):
        return COLOR_NATIVE
    if impl in SIMD_IMPLS:
        return COLOR_SIMD
    return COLOR_BASELINE


def split_id(bench_id: str) -> tuple[str, str, str]:
    """Split `{op}/{corpus}/{impl}` where `op` may itself contain slashes."""
    parts = bench_id.split("/")
    if len(parts) < 3:
        return "", "", ""
    return "/".join(parts[:-2]), parts[-2], parts[-1]


def load_docs() -> dict[tuple[str, bool], dict]:
    missing = [path.name for path in RUN_JSON.values() if not path.is_file()]
    if missing:
        sys.exit(f"missing run document(s) {', '.join(missing)}; run benches/report.py --run")
    native_paths = [path for path in NATIVE_RUN_JSON.values() if path.is_file()]
    if native_paths and len(native_paths) != len(NATIVE_RUN_JSON):
        missing_native = [
            path.name for path in NATIVE_RUN_JSON.values() if not path.is_file()
        ]
        sys.exit(
            f"partial native run documents (missing {', '.join(missing_native)}); "
            "rerun benches/report.py --run"
        )
    docs = {}
    for native, mapping in ((False, RUN_JSON), (True, NATIVE_RUN_JSON)):
        for target, path in mapping.items():
            if path.is_file():
                docs[(target, native)] = json.loads(path.read_text())
    if len({doc["config_hash"] for doc in docs.values()}) > 1:
        sys.exit("run documents used different configs; rerun benches/report.py --run")
    generic_starts = [
        doc["session_start"] for (_, native), doc in docs.items() if not native
    ]
    native_starts = [
        doc["session_start"] for (_, native), doc in docs.items() if native
    ]
    if native_starts and min(native_starts) < max(generic_starts):
        sys.exit(
            "native sonic-rs run documents predate the latest generic document; "
            "rerun benches/report.py --run"
        )
    return docs


def result_row(result: dict, impl: str) -> dict:
    estimate = result["estimate"]
    return {
        "benchmark": None,
        "corpus": None,
        "impl": impl,
        "mean_ns": estimate["mean_ns"],
        "median_ns": estimate["median_ns"],
        "mad_ns": estimate["mad_ns"],
        "ci_ns": estimate.get("ci"),
        "samples": result["samples"]["count"],
        "clone_share_pct": result.get("clone_share_pct"),
    }


def collect_run(docs: dict[tuple[str, bool], dict]) -> list[dict]:
    """Latest results for every comparison benchmark."""
    out = []
    seen: set[tuple[str, str, str]] = set()
    for (_, native), doc in docs.items():
        for result in doc["results"]:
            op, corpus, impl = split_id(result["id"])
            if op not in OPS or corpus not in OPS[op]:
                continue
            if native:
                if impl != NATIVE_IMPL:
                    continue
                display_impl = f"{NATIVE_IMPL}-native"
            else:
                if impl not in IMPLS:
                    continue
                display_impl = impl
            key = (op, corpus, display_impl)
            if key in seen:
                sys.exit(f"duplicate result row {'/'.join(key)}; rerun benches/report.py --run")
            seen.add(key)
            row = result_row(result, display_impl)
            row["benchmark"] = op
            row["corpus"] = corpus
            out.append(row)
    return out


def collect_diagnostics(docs: dict[tuple[str, bool], dict]) -> list[dict]:
    out = []
    seen: set[tuple[str, str, str]] = set()
    for (_, native), doc in docs.items():
        if native:
            continue
        for result in doc["results"]:
            op, corpus, impl = split_id(result["id"])
            if op not in DIAGNOSTIC_OPS or corpus not in ALL_CORPORA or impl not in IMPLS:
                continue
            key = (op, corpus, impl)
            if key in seen:
                sys.exit(f"duplicate diagnostic row {'/'.join(key)}; rerun benches/report.py --run")
            seen.add(key)
            row = result_row(result, impl)
            row["benchmark"] = op
            row["corpus"] = corpus
            out.append(row)
    out.sort(key=lambda r: (r["benchmark"], ALL_CORPORA.index(r["corpus"]), r["impl"]))
    return out


def cargo_env(native: bool) -> dict[str, str]:
    env = os.environ.copy()
    if "CARGO_ENCODED_RUSTFLAGS" in env:
        sys.exit("CARGO_ENCODED_RUSTFLAGS is set; unset it before running report.py")
    rustflags = env.get("RUSTFLAGS", "").strip()
    if native:
        env["RUSTFLAGS"] = f"{rustflags} -C target-cpu=native".strip()
    elif "target-cpu" in rustflags:
        sys.exit("RUSTFLAGS contains target-cpu; unset it for the generic run")
    return env


def run_benches(args: argparse.Namespace) -> None:
    RUN_DIR.mkdir(parents=True, exist_ok=True)
    for path in (*RUN_JSON.values(), *NATIVE_RUN_JSON.values()):
        path.unlink(missing_ok=True)
    common = [
        "--no-resume",
        "--precision", f"{args.precision:g}%",
        "--max-time", args.max_time,
    ]
    generic_env = cargo_env(False)
    native_env = cargo_env(True)
    runs = [
        (RUN_JSON, [], generic_env),
        (NATIVE_RUN_JSON, [NATIVE_IMPL], native_env),
    ]
    for mapping, prefix_args, env in runs:
        for target, out in mapping.items():
            cmd = [
                "cargo", "bench", "--locked", "-p", "solitary-json-benches", "--bench", target, "--",
                *prefix_args,
                "--json", str(out),
                *common,
            ]
            flags = env.get("RUSTFLAGS", "").strip()
            shown = f"RUSTFLAGS={flags} " if flags else ""
            print(f"$ {shown}" + " ".join(cmd), flush=True)
            subprocess.run(cmd, cwd=REPO, check=True, env=env)


def fmt_size(n: float) -> str:
    return f"{n / 1e6:.1f} MB" if n >= 1e6 else f"{n / 1e3:.0f} KB"


def fmt_mb(v: float) -> str:
    return f"{v:,.0f}" if v >= 100 else (f"{v:.1f}" if v >= 10 else f"{v:.2f}")


def plot_cells(
    record: dict, title: str, cells: list[tuple[str, list[dict]]], path: Path
) -> None:
    cells = [(label, rows) for label, rows in cells if rows]
    if not cells:
        return

    handles = [
        Patch(color=COLOR_OURS, label="solitary-json (this crate)"),
        Patch(color=COLOR_SIMD, label="other SIMD / assembly implementations"),
        Patch(color=COLOR_BASELINE, label="serde_json baseline"),
        Patch(color=COLOR_NATIVE, label="sonic-rs with -C target-cpu=native"),
    ]
    legend_rows = math.ceil(len(handles) / LEGEND_COLUMNS)
    legend_bottom_in = FOOTER_BOTTOM_IN + FOOTER_HEIGHT_IN + FOOTER_LEGEND_GAP_IN
    legend_height_in = LEGEND_ROW_HEIGHT_IN * legend_rows + LEGEND_PADDING_IN
    legend_top_in = legend_bottom_in + legend_height_in
    bottom_in = legend_top_in + LEGEND_AXES_GAP_IN + TICK_LABEL_SPACE_IN

    nrows = math.ceil(len(cells) / 2)
    height = ROW_HEIGHT_IN * nrows + bottom_in + TOP_MARGIN_IN
    fig, axes = plt.subplots(nrows, 2, figsize=(10, height), squeeze=False)
    fig.subplots_adjust(
        left=0.16, right=0.94, top=1 - TOP_MARGIN_IN / height,
        bottom=bottom_in / height, hspace=0.55, wspace=0.75,
    )

    for ax, (label, rows) in zip(axes.flat, cells):
        names = [r["impl"] for r in rows]
        values = [r["mb_s"] for r in rows]
        colors = [color(r["impl"]) for r in rows]
        y = range(len(rows))

        ax.barh(y, values, color=colors, height=0.62)
        ax.set_yticks(y, names, fontsize=9)
        ax.invert_yaxis()
        top = max(values)
        ax.set_xlim(0, top * 1.25)
        ax.xaxis.set_major_formatter(FuncFormatter(lambda x, _: f"{x:g}"))
        ax.grid(axis="x", which="major", alpha=0.35)
        ax.set_axisbelow(True)
        ax.tick_params(axis="x", labelsize=8)
        for yi, v in zip(y, values):
            ax.text(v + top * 0.015, yi, fmt_mb(v), va="center", fontsize=8, color="#333")
        ax.set_title(label, fontsize=11)

    for ax in axes.flat[len(cells):]:
        ax.axis("off")

    fig.suptitle(
        f"{title} (MB/s, higher is better)", fontsize=13,
        y=1 - TITLE_TOP_GAP_IN / height, va="top",
    )
    fig.legend(
        handles=handles, loc="lower center",
        bbox_to_anchor=(0.5, legend_bottom_in / height),
        ncol=LEGEND_COLUMNS, fontsize=8, frameon=False, borderaxespad=0.0,
    )
    fig.text(
        0.5, FOOTER_BOTTOM_IN / height,
        f"{record['cpu']}   |   {record['rustc'].split(' (')[0]}   |   {record['date']}",
        ha="center", va="bottom", fontsize=7.5, color="#555",
    )
    fig.savefig(path)
    plt.close(fig)


def bench_cells(record: dict, bench: str) -> list[tuple[str, list[dict]]]:
    cells = []
    for corpus in OPS[bench]:
        rows = sorted(
            (
                r
                for r in record["results"]
                if r["benchmark"] == bench and r["corpus"] == corpus
            ),
            key=lambda r: r["mb_s"],
            reverse=True,
        )
        if rows:
            label = f"{corpus} ({fmt_size(record['corpus_bytes'][corpus])})"
            cells.append((label, rows))
    return cells


def serde_cells(record: dict) -> list[tuple[str, list[dict]]]:
    cells = []
    for bench, label in (("parse/serde", "parse"), ("serialize/serde", "serialize")):
        rows = sorted(
            (
                r
                for r in record["results"]
                if r["benchmark"] == bench and r["corpus"] == TYPED_CORPUS
            ),
            key=lambda r: r["mb_s"],
            reverse=True,
        )
        if rows:
            size = fmt_size(record["corpus_bytes"][TYPED_CORPUS])
            cells.append((f"{label} {TYPED_CORPUS} ({size})", rows))
    return cells


def render_charts(record: dict) -> list[str]:
    RESULTS.mkdir(parents=True, exist_ok=True)
    written = []
    for bench in ("parse", "serialize"):
        cells = bench_cells(record, bench)
        if cells:
            svg = RESULTS / f"{bench}.svg"
            plot_cells(record, f"{bench} throughput", cells, svg)
            written.append(svg.name)
    cells = serde_cells(record)
    if cells:
        svg = RESULTS / "serde.svg"
        plot_cells(record, "serde typed throughput", cells, svg)
        written.append(svg.name)
    return written


def summarize(record: dict) -> None:
    for bench, corpora in OPS.items():
        for corpus in corpora:
            rows = {
                r["impl"]: r["mb_s"]
                for r in record["results"]
                if r["benchmark"] == bench and r["corpus"] == corpus
            }
            if not rows:
                continue
            cells = "  ".join(f"{k}={v:8.2f}" for k, v in rows.items())
            print(f"{bench:16} {corpus:18} {cells}")
            ours = rows.get(OURS)
            if ours:
                ratios = "  ".join(f"{k}={ours / v:8.1f}x" for k, v in rows.items() if k != OURS)
                print(f"{'':35} vs {OURS}: {ratios}")


def main() -> None:
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.add_argument("--run", action="store_true", help="run the benches before collecting")
    parser.add_argument(
        "--full", action="store_true",
        help="with --run: tighten precision and the per-bench time cap instead of the quick "
        "configuration (explicit --precision/--max-time override)",
    )
    parser.add_argument(
        "--precision", type=float, default=None,
        help="target CI half-width in percent (default: 2, or 1 with --full)",
    )
    parser.add_argument(
        "--max-time", default=None,
        help="per-bench wall-time cap (default: 3s, or 10s with --full)",
    )
    parser.add_argument(
        "--render-only", action="store_true",
        help="re-render SVG charts from benches/results/benchmarks.json without reading "
        "run documents or rewriting the record",
    )
    args = parser.parse_args()
    if args.run and args.render_only:
        parser.error("--run and --render-only are mutually exclusive")
    if not args.run:
        unused = [
            flag
            for flag, given in (
                ("--full", args.full),
                ("--precision", args.precision is not None),
                ("--max-time", args.max_time is not None),
            )
            if given
        ]
        if unused:
            parser.error(f"{', '.join(unused)} can only be used with --run")

    if args.render_only:
        if not RECORD.is_file():
            sys.exit(f"missing record {RECORD}; run benches/report.py --run first")
        record = json.loads(RECORD.read_text())
        written = render_charts(record)
        print(f"rendered {' / '.join(written)} from {RECORD}")
        return

    if args.precision is None:
        args.precision = 1.0 if args.full else 2.0
    if args.max_time is None:
        args.max_time = "10s" if args.full else "3s"
    if args.run:
        run_benches(args)

    if not any(path.is_file() for path in RUN_JSON.values()):
        sys.exit(f"no run documents in {RUN_DIR}; run `cargo bench -p solitary-json-benches --bench <target> -- --json ...` first")
    docs = load_docs()
    results = collect_run(docs)
    if not results:
        sys.exit("no comparison results found; run the parse and serialize benches first")
    diagnostics = collect_diagnostics(docs)

    sizes = corpus_sizes()
    missing_data = sorted(
        {r["corpus"] for r in results + diagnostics if r["corpus"] not in sizes}
    )
    if missing_data:
        sys.exit(f"missing corpus file(s) for {missing_data} in {DATA}")
    first = next(iter(docs.values()))
    started = min(doc["session_start"] for doc in docs.values())
    warnings = sorted({
        warning
        for doc in docs.values()
        for warning in doc.get("environment_warnings", [])
    })
    record = {
        "date": dt.datetime.fromtimestamp(started, dt.UTC).strftime("%Y-%m-%d"),
        **base_environment(),
        "config": first["config"],
        "environment_warnings": warnings,
        "corpus_bytes": sizes,
        "results": results,
        "diagnostics": diagnostics,
    }
    for r in results + diagnostics:
        time_ns = r["median_ns"] or r["mean_ns"]
        r["mb_s"] = sizes[r["corpus"]] * 1e3 / time_ns
    order = {
        (bench, corpus): i
        for i, (bench, corpus) in enumerate(
            (bench, corpus) for bench, corpora in OPS.items() for corpus in corpora
        )
    }
    record["results"] = sorted(
        results, key=lambda r: (order[(r["benchmark"], r["corpus"])], -r["mb_s"])
    )

    RESULTS.mkdir(parents=True, exist_ok=True)
    out = RECORD
    out.write_text(json.dumps(record, indent=2) + "\n")
    written = render_charts(record)

    summarize(record)
    print(f"\nwrote {out} plus {' / '.join(written)} in {RESULTS}")


if __name__ == "__main__":
    main()
