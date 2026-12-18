---
name: Quant Analysis
description: 在隔离持久化的 Python 科学计算内核中基于真实工作区行情与自选股运行统计检验、蒙特卡洛仿真、回测及多轮增量量化建模
---

# Quantitative Modeling & Persistent Python Kernel Workflow

When the user asks for statistical analysis, Monte Carlo valuation, watchlist portfolio correlation/optimization, factor backtesting, regression, or incremental follow-up calculations:

1. **Reuse Live Persistent Kernel Variables First (IPython-style Session)**:
   - Each conversation owns a persistent isolated Wasm Python kernel (`numpy`, `scipy`, `pandas`, `statsmodels`, `sklearn`).
   - All top-level variables (e.g., `candles`, `ret_df`, `cov_matrix`, `mc_paths`, fitted regression objects) stay alive in memory across `run_python_analysis` calls until explicitly released.
   - Check the **Python Sandbox Persistent Kernel** variable manifest in your system context before writing code.
   - If the required DataFrame/matrix is already in kernel memory, write **short incremental code** directly referencing those variables instead of re-fetching `folio.get_candles_batch` or recomputing expensive simulations.
   - If a `[SYSTEM NOTICE — Python Sandbox Kernel Released]` appears, **never** reference old variable names directly — re-fetch data or reload saved artifact tables/series with `folio.load_artifact_tables(artifact_id)` / `folio.load_artifact_series(artifact_id)`.
   - Set `save_artifact: false` for lightweight exploratory preprocessing/cleanup cells so the workspace artifact list remains clean; omit it (or set `true`) when emitting final metrics/tables/series.

2. **Pre-Installed `folio` SDK (Read-Only Host RPC & Kernel Memory Control)**:
   - **Data Access**:
     - `folio.get_watchlist()` -> list of watchlist items
     - `folio.get_quote(symbol)` / `folio.get_quotes(symbols)`
     - `folio.get_candles(symbol, range="1Y")` / `folio.get_candles_batch(symbols, range="1Y")` -> `pandas.DataFrame` (`date`, `open`, `high`, `low`, `close`, `volume`)
     - `folio.get_financials(symbol, period="annual", limit=5)` -> dict of `pandas.DataFrame`
     - `folio.get_peers(symbol)` -> `pandas.DataFrame`
     - `folio.get_news(symbol, limit=10)` -> list of news dicts
     - `folio.read_artifact(artifact_id)` -> full artifact dict
     - `folio.load_artifact_tables(artifact_id)` / `folio.load_artifact_series(artifact_id)` -> `dict[str, pd.DataFrame]`
   - **Structured Output Emission (Rendered Natively in Desktop UI)**:
     - `folio.emit_metrics(title, dict_of_kpis)`
     - `folio.emit_table(title, df_or_list_of_dicts)`
     - `folio.emit_series(title, x_labels, {"Series A": [...], "Series B": [...]})`
   - **Explicit Memory & Lifecycle Control**:
     - `folio.vars()` -> inspect live variable names, types, shapes, and byte sizes
     - `folio.release("var1", "var2")` -> free specific large arrays/DataFrames while keeping other results alive
     - `folio.clear()` -> wipe all user variables while keeping the kernel warm
     - `folio.close()` -> explicitly destroy the persistent kernel and return memory to the OS

3. **Strict Sandbox Rules**:
   - **NEVER** import `matplotlib`, `seaborn`, `plotly`, `socket`, `urllib`, `http`, `subprocess`, `ctypes`, or `pip` — they are blocked by security policy; emit data via `folio.emit_series` / `folio.emit_table` / `folio.emit_metrics` instead.
   - **NEVER** attempt local file I/O (`open("/etc/...")`, etc.) or hardcoded network endpoints.
   - Guard against division by zero, `NaN` / `inf` (coerce or drop before calling `emit_*`), and empty DataFrames.

4. **Verify & Synthesize Findings**:
   - Sanity-check sample sizes, date overlap, NaN handling, and extreme outliers; summarize quantitative conclusions, key statistical intervals (P10/P50/P90, Sharpe, correlation, p-value), and cite retrieved data sources cleanly.
