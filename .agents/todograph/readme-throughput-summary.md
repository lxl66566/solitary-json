---
id: readme-throughput-summary
description: Derive README throughput claims from benchmarks.json automatically to prevent record drift
status: open
priority: 2
type: task
tags: [bench, docs]
created_at: 2026-12-31T15:57:53.747949532Z
updated_at: 2026-12-31T15:57:53.747949532Z
---
The README Benchmarks section (throughput ranges, per-corpus ranking claims) is derived by hand from benches/results/benchmarks.json. Each record refresh can leave the committed claims drifting from the committed record; the v0.2.0 release prep recomputed them with a throwaway script.

Next slice: extend report.py (or add a small benches/summary.py) to print README-ready claim lines directly from the record, and wire the printed summary into the release checklist.