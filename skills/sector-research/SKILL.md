---
name: Sector Research
description: 行业筛选、竞争格局定位与多标的可比公司横向估值对比
---

# Sector Research Workflow

1. Use `screen_stocks` or `search_stock` to identify key sector leaders and challengers.
2. Execute `compare_companies` across 3-6 peer tickers to benchmark revenue growth, gross/operating margins, P/E, EV/EBITDA, and ROE.
3. **Verify**: confirm peer fiscal-period comparability and exclude missing/negative-denominator anomalies when computing group medians.
4. Open charts for leading names with `create_chart` and summarize relative valuation dispersion via `create_research_report`.
