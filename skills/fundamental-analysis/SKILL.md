---
name: Fundamental Analysis
description: 三大财务报表拆解、护城河与资本回报率（ROE/ROIC）深度基本面分析
---

# Fundamental Analysis Workflow

1. Call `get_company_profile` and `get_quote` to anchor current market capitalization and valuation context.
2. Fetch `get_income_statement`, `get_balance_sheet`, `get_cash_flow_statement`, `get_key_metrics`, and `get_financial_ratios` (4+ periods).
3. Run `calculate_growth_rates` to verify revenue YoY, multi-year CAGR, and operating leverage deterministically.
4. Assess FCF conversion ratio — `free_cash_flow / net_income`, balance sheet net cash/debt, and ROIC durability.
5. Persist conclusions via `create_research_report` with full `EvidenceRef` citations.
