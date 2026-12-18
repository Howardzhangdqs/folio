---
name: Portfolio Analysis
description: 自选股与组合标的风险敞口、Beta 特征、估值分散度与基本面健壮性体检
---

# Portfolio Analysis Workflow

1. Review current watchlist tickers from workspace context; use `update_watchlist` if adding or pruning names is requested.
2. Run `compare_companies` across watchlist holdings (and `run_python_analysis` if return correlation or risk contribution math is needed).
3. **Verify**: check sample date alignment, currency/market differences, and outlier multiples before interpreting concentration risk.
4. Highlight high-beta or stretched-multiple positions and recommend hedging/rebalancing priorities in `create_research_report`.
