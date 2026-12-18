---
name: Technical Analysis
description: K 线趋势、均线排列（SMA5/20/50）、RSI-14、MACD 与布林带多维度技术面研判
---

# Technical Analysis Workflow

1. Call `get_historical_prices` to store OHLCV bars as a `dataset_ref` artifact without flooding the context window.
2. Call `calculate_technical_indicators` to compute SMA(5/20/50), EMA(12/26), RSI(14), MACD(12,26,9), and Bollinger Bands(20,2).
3. **Verify**: confirm candle count sufficiency (>=50 bars for SMA50/MACD) and reconcile latest indicator close against live `get_quote`.
4. Call `create_chart` with recommended indicator overlays (`SMA20`, `SMA50`) to update the native GPUI chart pane.
5. Summarize trend structure, momentum divergence, and key support/resistance bands with exact timestamps.
