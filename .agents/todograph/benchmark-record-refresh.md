---
id: benchmark-record-refresh
description: Generate final strict-JSON benchmark record and SVG charts with report.py --run --full; commit results
status: done
priority: 1
type: task
tags: [bench, docs]
created_at: 2026-12-29T13:10:48.819302094Z
updated_at: 2026-12-29T15:14:29.225987463Z
done_at: 2026-12-29T15:14:29.225987463Z
---
benches/results/ currently has no benchmark record or charts, so the README image links have no files on main.

Current state: parser, de, and Map performance work has landed; benches/report.py and benches/ab.py target the strict-JSON corpora and both benchmark modes, and methodology and gates are recorded in AGENTS.md. Next slice: run `uv run benches/report.py --run --full` under the exclusive benchmark lock with a timeout, verify the expected groups/corpora and README chart links, then commit benches/results/benchmarks.json plus the four SVG charts.
