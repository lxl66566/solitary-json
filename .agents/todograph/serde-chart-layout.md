---
id: serde-chart-layout
description: "Improve serde benchmark SVG layout: combine parse/serialize serde panels or use full-width single-axis layout to remove blank space"
status: done
priority: 2
type: task
tags: [bench, docs]
created_at: 2026-12-29T19:31:27.30682798Z
updated_at: 2026-12-30T03:31:21.35347809Z
done_at: 2026-12-30T03:31:21.35347809Z
---
Current state: completed; serde parse and serialize share one `serde.svg` chart with two full-width filled panels.

Completed: `benches/report.py` renders `parse.svg` and `serialize.svg` for native DOM groups and one `serde.svg` with parse and serialize panels for `typed.json`; the right plot margin was widened to keep the largest x-axis tick labels inside the figure. README and AGENTS.md links and chart docs were updated, the old per-group serde SVGs were removed, and the charts regenerated from the committed record with `uv run benches/report.py --render-only`; matplotlib renderer bounding-box checks report no clipped text or overlapping axes.

Next slice: none.
