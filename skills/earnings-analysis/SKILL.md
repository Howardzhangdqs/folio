---
name: Earnings Analysis
description: 财报季度业绩回顾、利润率变化、管理层指引与业绩超预期/不及预期拆解
---

# Earnings Analysis Workflow

1. Pull quarterly and annual statements via `get_income_statement` and `get_cash_flow_statement`.
2. Check `get_stock_news` for recent earnings commentary and guidance revisions.
3. Run `calculate_growth_rates` to isolate top-line acceleration/deceleration and margin expansion/compression.
4. **Verify**: cross-check GAAP vs operating cash flow conversion and confirm reporting periods (`Q*` vs `FY*`) align before drawing beat/miss conclusions.
5. Synthesize key beat/miss drivers and forward watch items via `create_research_report` with exact cited numbers.
