---
id: benchmark-record-refresh-after-freeze
description: Refresh benchmark record, charts, and README throughput summary after the optimization freeze decision
status: done
priority: 2
type: task
tags: [bench, docs]
created_at: 2026-12-30T13:16:57.272288935Z
updated_at: 2026-12-30T15:36:30.584120092Z
done_at: 2026-12-30T15:36:27.658249917Z
---
Completed on 2026-12-30: reran the full benchmark record with `uv run benches/report.py --run --full` under the exclusive benchmark lock, refreshed `benches/results/benchmarks.json` and the three SVG charts, and updated the README metadata, throughput table, and comparison summary to match. All expected native DOM corpora and serde typed groups are present.