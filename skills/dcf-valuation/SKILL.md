---
name: DCF Valuation
description: 两阶段自由现金流折现模型与 WACC × 永续增长率敏感性估值建模
---

# DCF Valuation Workflow

1. Retrieve latest cash flow statement (`get_cash_flow_statement`), balance sheet (`get_balance_sheet`), and diluted shares via `get_income_statement`.
2. Establish transparent base FCF, 5-year FCF growth, WACC, and terminal growth assumptions (explicitly tagged as `UserAssumption` / `ModelEstimate`).
3. Execute `calculate_dcf` (passing decimal rates such as `0.095`, never percentages like `9.5`) to compute implied equity value, per-share target price, upside %, and the 5x5 sensitivity matrix.
4. **Verify**: sanity-check that `base_fcf > 0`, `wacc > terminal_growth_rate`, net cash/debt matches balance sheet, and implied price aligns with current share count.
5. Document valuation drivers, assumptions, and downside sensitivity in `create_research_report` citing exact tool outputs.
