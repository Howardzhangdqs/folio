---
name: Investment Memo
description: 买方机构标准投研备忘录（核心论点、财务模型、同业对比、反方假设与关键风险）
---

# Investment Memo Workflow

1. Gather full profile, quote, 4-year statements, and recent news (`get_company_profile`, `get_quote`, `get_income_statement`, `get_cash_flow_statement`, `get_stock_news`).
2. Run deterministic valuation (`calculate_dcf`), growth (`calculate_growth_rates`), and peer benchmarking (`compare_companies`).
3. Synthesize a structured buy-side memo via `create_research_report` covering: Thesis, Variant Perception, Financial Quality, Valuation & Sensitivity, Bear Case, and Falsifiable Catalysts.
