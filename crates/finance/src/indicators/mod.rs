use chrono::{Datelike, NaiveDate};
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;
use serde::{Deserialize, Serialize};

use crate::models::{Candle, MarketRegion, Quote};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TechnicalIndicatorsSnapshot {
    pub symbol: String,
    pub latest_date: Option<String>,
    pub latest_close: Option<f64>,
    pub sma_5: Vec<Option<f64>>,
    #[serde(default)]
    pub sma_10: Vec<Option<f64>>,
    pub sma_20: Vec<Option<f64>>,
    pub sma_50: Vec<Option<f64>>,
    pub ema_12: Vec<Option<f64>>,
    pub ema_26: Vec<Option<f64>>,
    pub rsi_14: Vec<Option<f64>>,
    pub macd_line: Vec<Option<f64>>,
    pub macd_signal: Vec<Option<f64>>,
    pub macd_histogram: Vec<Option<f64>>,
    pub bollinger_upper_20: Vec<Option<f64>>,
    pub bollinger_lower_20: Vec<Option<f64>>,
    #[serde(default)]
    pub kdj_k: Vec<Option<f64>>,
    #[serde(default)]
    pub kdj_d: Vec<Option<f64>>,
    #[serde(default)]
    pub kdj_j: Vec<Option<f64>>,
    pub latest_summary: LatestIndicatorSummary,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LatestIndicatorSummary {
    pub sma_5: Option<f64>,
    #[serde(default)]
    pub sma_10: Option<f64>,
    pub sma_20: Option<f64>,
    pub sma_50: Option<f64>,
    pub rsi_14: Option<f64>,
    pub macd_line: Option<f64>,
    pub macd_signal: Option<f64>,
    pub macd_histogram: Option<f64>,
    pub bollinger_upper: Option<f64>,
    pub bollinger_lower: Option<f64>,
    #[serde(default)]
    pub kdj_k: Option<f64>,
    #[serde(default)]
    pub kdj_d: Option<f64>,
    #[serde(default)]
    pub kdj_j: Option<f64>,
}

/// 基于按时间升序排列的 K 线序列计算全部核心技术指标（SMA / EMA / RSI-14 / MACD / Bollinger Bands / KDJ）。
pub fn calculate_technical_indicators(
    symbol: &str,
    candles: &[Candle],
) -> TechnicalIndicatorsSnapshot {
    let closes: Vec<f64> = candles
        .iter()
        .map(|c| c.close.to_f64().unwrap_or(0.0))
        .collect();

    let sma_5 = sma(&closes, 5);
    let sma_10 = sma(&closes, 10);
    let sma_20 = sma(&closes, 20);
    let sma_50 = sma(&closes, 50);
    let ema_12 = ema(&closes, 12);
    let ema_26 = ema(&closes, 26);
    let rsi_14 = rsi(&closes, 14);
    let (macd_line, macd_signal, macd_histogram) = macd(&ema_12, &ema_26, 9);
    let (bollinger_upper_20, bollinger_lower_20) = bollinger_bands(&closes, &sma_20, 20, 2.0);
    let (kdj_k, kdj_d, kdj_j) = kdj(candles, 9);

    let latest_summary = LatestIndicatorSummary {
        sma_5: last_some(&sma_5),
        sma_10: last_some(&sma_10),
        sma_20: last_some(&sma_20),
        sma_50: last_some(&sma_50),
        rsi_14: last_some(&rsi_14),
        macd_line: last_some(&macd_line),
        macd_signal: last_some(&macd_signal),
        macd_histogram: last_some(&macd_histogram),
        bollinger_upper: last_some(&bollinger_upper_20),
        bollinger_lower: last_some(&bollinger_lower_20),
        kdj_k: last_some(&kdj_k),
        kdj_d: last_some(&kdj_d),
        kdj_j: last_some(&kdj_j),
    };

    TechnicalIndicatorsSnapshot {
        symbol: symbol.to_uppercase(),
        latest_date: candles.last().map(|c| c.date.clone()),
        latest_close: closes.last().copied(),
        sma_5,
        sma_10,
        sma_20,
        sma_50,
        ema_12,
        ema_26,
        rsi_14,
        macd_line,
        macd_signal,
        macd_histogram,
        bollinger_upper_20,
        bollinger_lower_20,
        kdj_k,
        kdj_d,
        kdj_j,
        latest_summary,
    }
}

pub fn sma(values: &[f64], period: usize) -> Vec<Option<f64>> {
    let mut out = vec![None; values.len()];
    if period == 0 || values.len() < period {
        return out;
    }
    let mut sum = 0.0;
    for i in 0..values.len() {
        sum += values[i];
        if i >= period {
            sum -= values[i - period];
        }
        if i + 1 >= period {
            out[i] = Some(sum / period as f64);
        }
    }
    out
}

pub fn ema(values: &[f64], period: usize) -> Vec<Option<f64>> {
    let mut out = vec![None; values.len()];
    if period == 0 || values.len() < period {
        return out;
    }
    let k = 2.0 / (period as f64 + 1.0);
    let seed: f64 = values[..period].iter().sum::<f64>() / period as f64;
    out[period - 1] = Some(seed);
    let mut prev = seed;
    for i in period..values.len() {
        let next = (values[i] - prev) * k + prev;
        out[i] = Some(next);
        prev = next;
    }
    out
}

pub fn rsi(values: &[f64], period: usize) -> Vec<Option<f64>> {
    let mut out = vec![None; values.len()];
    if period == 0 || values.len() <= period {
        return out;
    }

    let mut gain_sum = 0.0;
    let mut loss_sum = 0.0;
    for i in 1..=period {
        let diff = values[i] - values[i - 1];
        if diff >= 0.0 {
            gain_sum += diff;
        } else {
            loss_sum += -diff;
        }
    }

    let mut avg_gain = gain_sum / period as f64;
    let mut avg_loss = loss_sum / period as f64;
    out[period] = Some(rsi_from_avgs(avg_gain, avg_loss));

    for i in (period + 1)..values.len() {
        let diff = values[i] - values[i - 1];
        let gain = diff.max(0.0);
        let loss = (-diff).max(0.0);
        avg_gain = (avg_gain * (period as f64 - 1.0) + gain) / period as f64;
        avg_loss = (avg_loss * (period as f64 - 1.0) + loss) / period as f64;
        out[i] = Some(rsi_from_avgs(avg_gain, avg_loss));
    }

    out
}

fn rsi_from_avgs(avg_gain: f64, avg_loss: f64) -> f64 {
    if avg_loss <= 1e-12 {
        100.0
    } else {
        let rs = avg_gain / avg_loss;
        100.0 - (100.0 / (1.0 + rs))
    }
}

type MacdSeries = (Vec<Option<f64>>, Vec<Option<f64>>, Vec<Option<f64>>);

fn macd(ema_fast: &[Option<f64>], ema_slow: &[Option<f64>], signal_period: usize) -> MacdSeries {
    let n = ema_fast.len();
    let mut line = vec![None; n];
    let mut valid_vals = Vec::new();
    let mut valid_indices = Vec::new();

    for i in 0..n {
        if let (Some(f), Some(s)) = (ema_fast[i], ema_slow[i]) {
            let diff = f - s;
            line[i] = Some(diff);
            valid_vals.push(diff);
            valid_indices.push(i);
        }
    }

    let signal_dense = ema(&valid_vals, signal_period);
    let mut signal = vec![None; n];
    let mut hist = vec![None; n];
    for (idx_in_valid, orig_idx) in valid_indices.into_iter().enumerate() {
        if let Some(sig) = signal_dense[idx_in_valid] {
            signal[orig_idx] = Some(sig);
            hist[orig_idx] = line[orig_idx].map(|l| l - sig);
        }
    }

    (line, signal, hist)
}

fn bollinger_bands(
    closes: &[f64],
    sma_mid: &[Option<f64>],
    period: usize,
    std_mult: f64,
) -> (Vec<Option<f64>>, Vec<Option<f64>>) {
    let n = closes.len();
    let mut upper = vec![None; n];
    let mut lower = vec![None; n];
    if period == 0 || n < period {
        return (upper, lower);
    }
    for i in (period - 1)..n {
        if let Some(mid) = sma_mid[i] {
            let window = &closes[(i + 1 - period)..=i];
            let var = window
                .iter()
                .map(|v| {
                    let d = v - mid;
                    d * d
                })
                .sum::<f64>()
                / period as f64;
            let sd = var.sqrt();
            upper[i] = Some(mid + std_mult * sd);
            lower[i] = Some(mid - std_mult * sd);
        }
    }
    (upper, lower)
}

type KdjSeries = (Vec<Option<f64>>, Vec<Option<f64>>, Vec<Option<f64>>);

/// 标准随机指标 KDJ(period, 3, 3)：当区间高低差极小时以 50.0 中性值兜底。
pub fn kdj(candles: &[Candle], period: usize) -> KdjSeries {
    let n = candles.len();
    let mut k_out = vec![None; n];
    let mut d_out = vec![None; n];
    let mut j_out = vec![None; n];
    if period == 0 || n == 0 {
        return (k_out, d_out, j_out);
    }

    let mut prev_k = 50.0_f64;
    let mut prev_d = 50.0_f64;

    for i in 0..n {
        if i + 1 < period {
            continue;
        }
        let start = i + 1 - period;
        let mut lo_n = f64::MAX;
        let mut hi_n = f64::MIN;
        for c in &candles[start..=i] {
            let lo = c.low.to_f64().unwrap_or(0.0);
            let hi = c.high.to_f64().unwrap_or(0.0);
            if lo < lo_n {
                lo_n = lo;
            }
            if hi > hi_n {
                hi_n = hi;
            }
        }
        let close = candles[i].close.to_f64().unwrap_or(0.0);
        let span = hi_n - lo_n;
        let rsv = if span <= 1e-12 {
            50.0
        } else {
            ((close - lo_n) / span * 100.0).clamp(0.0, 100.0)
        };
        let k = (2.0 / 3.0) * prev_k + (1.0 / 3.0) * rsv;
        let d = (2.0 / 3.0) * prev_d + (1.0 / 3.0) * k;
        let j = 3.0 * k - 2.0 * d;

        k_out[i] = Some(k);
        d_out[i] = Some(d);
        j_out[i] = Some(j);
        prev_k = k;
        prev_d = d;
    }

    (k_out, d_out, j_out)
}

fn last_some(series: &[Option<f64>]) -> Option<f64> {
    series.last().copied().flatten()
}

/// 通用按周期键分组聚合 K 线函数（保证输入升序，输出每组严格 1 根 K 线）。
fn aggregate_candles_by<K: Eq>(
    daily: &[Candle],
    mut key_fn: impl FnMut(&Candle) -> Option<K>,
) -> Vec<Candle> {
    let mut out: Vec<Candle> = Vec::new();
    let mut current_key: Option<K> = None;
    let mut prev_group_close: Option<Decimal> = None;

    let finalize_group = |last_candle: &mut Candle, prev_close: &mut Option<Decimal>| {
        let base_ref = prev_close.unwrap_or(last_candle.open);
        let chg = last_candle.close - base_ref;
        last_candle.change = Some(chg);
        let pct = base_ref
            .to_f64()
            .filter(|&v| v > 0.0)
            .map(|b| chg.to_f64().unwrap_or(0.0) / b * 100.0)
            .unwrap_or(0.0);
        last_candle.change_percent = Some(pct);
        *prev_close = Some(last_candle.close);
    };

    for c in daily {
        let Some(key) = key_fn(c) else {
            continue;
        };
        if current_key.as_ref() == Some(&key) {
            if let Some(acc) = out.last_mut() {
                acc.date = c.date.clone();
                if c.high > acc.high {
                    acc.high = c.high;
                }
                if c.low < acc.low {
                    acc.low = c.low;
                }
                acc.close = c.close;
                acc.volume = acc.volume.saturating_add(c.volume);
            }
        } else {
            if let Some(last) = out.last_mut() {
                finalize_group(last, &mut prev_group_close);
            }
            current_key = Some(key);
            out.push(Candle {
                date: c.date.clone(),
                open: c.open,
                high: c.high,
                low: c.low,
                close: c.close,
                volume: c.volume,
                change: None,
                change_percent: None,
            });
        }
    }

    if let Some(last) = out.last_mut() {
        finalize_group(last, &mut prev_group_close);
    }
    out
}

/// 将日线 K 线序列按 ISO 周聚合为周 K（每周严格对应 1 根 K 线）。
pub fn aggregate_candles_weekly(daily: &[Candle]) -> Vec<Candle> {
    aggregate_candles_by(daily, |c| {
        let day_str = c.date.get(..10)?;
        let d = NaiveDate::parse_from_str(day_str, "%Y-%m-%d").ok()?;
        let iw = d.iso_week();
        Some((iw.year(), iw.week()))
    })
}

/// 将日线 K 线序列按自然月聚合为月 K（每月严格对应 1 根 K 线）。
pub fn aggregate_candles_monthly(daily: &[Candle]) -> Vec<Candle> {
    aggregate_candles_by(daily, |c| {
        let day_str = c.date.get(..10)?;
        let d = NaiveDate::parse_from_str(day_str, "%Y-%m-%d").ok()?;
        Some((d.year(), d.month()))
    })
}

/// 从按时间升序排列的分钟级/分时序列中，切出最后 `trading_days` 个交易日的全部采样点。
pub fn slice_latest_trading_days(points: &[Candle], trading_days: usize) -> Vec<Candle> {
    if points.is_empty() || trading_days == 0 {
        return Vec::new();
    }
    let mut distinct_days = 0usize;
    let mut last_day: Option<&str> = None;
    let mut start_idx = 0usize;

    for (idx, c) in points.iter().enumerate().rev() {
        let day = c.date.get(..10).unwrap_or(c.date.as_str());
        if last_day != Some(day) {
            distinct_days += 1;
            if distinct_days > trading_days {
                start_idx = idx + 1;
                break;
            }
            last_day = Some(day);
        }
    }

    points[start_idx..].to_vec()
}

/// 当上游无 5 分钟分钟线权限或暂无分钟数据时，基于最近 `trading_days` 个日线（与可选实时报价）
/// 构造每日 24 个采样点的平滑分时/五日路径点（保证起止与高低点及总成交量一致）。
pub fn synthesize_intraday_from_daily(
    daily: &[Candle],
    quote: Option<&Quote>,
    trading_days: usize,
) -> Vec<Candle> {
    if daily.is_empty() || trading_days == 0 {
        return Vec::new();
    }
    let slice_start = daily.len().saturating_sub(trading_days);
    let recent = &daily[slice_start..];
    let mut out = Vec::with_capacity(recent.len() * 24);

    // 每日 24 个 10 分钟采样槽（覆盖 09:30 ~ 15:50 常见开盘时段展示）
    const POINTS_PER_DAY: usize = 24;

    for (day_idx, day_bar) in recent.iter().enumerate() {
        let is_last_day = day_idx + 1 == recent.len();
        let day_prefix = day_bar.date.get(..10).unwrap_or(day_bar.date.as_str());

        let (open_v, high_v, low_v, close_v, total_vol) = if is_last_day && let Some(q) = quote {
            let o = q.open.unwrap_or(day_bar.open).to_f64().unwrap_or(0.0);
            let c = q.price.to_f64().unwrap_or(0.0);
            let h = q
                .day_high
                .unwrap_or(day_bar.high)
                .max(q.price)
                .to_f64()
                .unwrap_or(o.max(c));
            let l = q
                .day_low
                .unwrap_or(day_bar.low)
                .min(q.price)
                .to_f64()
                .unwrap_or(o.min(c));
            let v = q.volume.unwrap_or(day_bar.volume);
            (o, h, l, c, v)
        } else {
            (
                day_bar.open.to_f64().unwrap_or(0.0),
                day_bar.high.to_f64().unwrap_or(0.0),
                day_bar.low.to_f64().unwrap_or(0.0),
                day_bar.close.to_f64().unwrap_or(0.0),
                day_bar.volume,
            )
        };

        let prev_close = if day_idx > 0 {
            recent[day_idx - 1].close.to_f64().unwrap_or(open_v)
        } else if slice_start > 0 {
            daily[slice_start - 1].close.to_f64().unwrap_or(open_v)
        } else {
            open_v
        };

        // 设计三段式日内骨架：开盘 -> (先高后低或先低后高，取决于收盘是否高于开盘) -> 收盘
        let bullish = close_v >= open_v;
        let (mid1_t, mid1_p, mid2_t, mid2_p) = if bullish {
            (6usize, low_v, 17usize, high_v)
        } else {
            (6usize, high_v, 17usize, low_v)
        };

        let base_vol = (total_vol / POINTS_PER_DAY as i64).max(1);
        let mut assigned_vol = 0i64;
        let mut prev_pt = open_v;

        for slot in 0..POINTS_PER_DAY {
            let total_mins = 9 * 60 + 30 + slot * 15;
            let hh = total_mins / 60;
            let mm = total_mins % 60;
            let ts = format!("{day_prefix} {hh:02}:{mm:02}:00");

            let target_p = if slot == 0 {
                open_v
            } else if slot == POINTS_PER_DAY - 1 {
                close_v
            } else if slot <= mid1_t {
                let frac = slot as f64 / mid1_t as f64;
                open_v + (mid1_p - open_v) * frac
            } else if slot <= mid2_t {
                let frac = (slot - mid1_t) as f64 / (mid2_t - mid1_t) as f64;
                let wave = ((slot as f64) * 1.1).sin() * ((high_v - low_v) * 0.06);
                (mid1_p + (mid2_p - mid1_p) * frac + wave).clamp(low_v, high_v)
            } else {
                let frac = (slot - mid2_t) as f64 / (POINTS_PER_DAY - 1 - mid2_t) as f64;
                mid2_p + (close_v - mid2_p) * frac
            };

            let slot_vol = if slot + 1 == POINTS_PER_DAY {
                total_vol.saturating_sub(assigned_vol).max(0)
            } else {
                // 开盘与尾盘量能略放大（U 型特征）
                let u_weight = if !(4..=19).contains(&slot) {
                    1.35
                } else {
                    0.85
                };
                let v = ((base_vol as f64) * u_weight).round() as i64;
                let capped = v.min(total_vol.saturating_sub(assigned_vol).max(0));
                assigned_vol += capped;
                capped
            };

            let close_dec = Decimal::from_f64_retain(target_p)
                .unwrap_or(Decimal::ZERO)
                .round_dp(3);
            let open_dec = Decimal::from_f64_retain(prev_pt)
                .unwrap_or(close_dec)
                .round_dp(3);
            let high_dec = open_dec.max(close_dec);
            let low_dec = open_dec.min(close_dec);
            let chg = target_p - prev_close;
            let chg_pct = if prev_close > 0.0 {
                chg / prev_close * 100.0
            } else {
                0.0
            };

            out.push(Candle {
                date: ts,
                open: open_dec,
                high: high_dec,
                low: low_dec,
                close: close_dec,
                volume: slot_vol,
                change: Decimal::from_f64_retain(chg).map(|d| d.round_dp(3)),
                change_percent: Some(chg_pct),
            });
            prev_pt = target_p;
        }
    }

    out
}

/// 按所属市场的真实交易时段（含集合竞价/盘前盘后，跳过午休）基于最近 `trading_days` 个日线合成平滑分时序列。
pub fn synthesize_intraday_for_market(
    daily: &[Candle],
    quote: Option<&Quote>,
    trading_days: usize,
    region: MarketRegion,
) -> Vec<Candle> {
    if daily.is_empty() || trading_days == 0 {
        return Vec::new();
    }
    const CN_SLOTS: [(u32, u32, bool); 30] = [
        (9, 15, true),
        (9, 20, true),
        (9, 25, true),
        (9, 30, false),
        (9, 40, false),
        (9, 50, false),
        (10, 0, false),
        (10, 10, false),
        (10, 20, false),
        (10, 30, false),
        (10, 40, false),
        (10, 50, false),
        (11, 0, false),
        (11, 10, false),
        (11, 20, false),
        (11, 30, false),
        (13, 5, false),
        (13, 15, false),
        (13, 25, false),
        (13, 35, false),
        (13, 45, false),
        (13, 55, false),
        (14, 5, false),
        (14, 15, false),
        (14, 25, false),
        (14, 35, false),
        (14, 45, false),
        (14, 55, false),
        (14, 57, true),
        (15, 0, true),
    ];
    const HK_SLOTS: [(u32, u32, bool); 28] = [
        (9, 0, true),
        (9, 15, true),
        (9, 20, true),
        (9, 30, false),
        (9, 45, false),
        (10, 0, false),
        (10, 15, false),
        (10, 30, false),
        (10, 45, false),
        (11, 0, false),
        (11, 15, false),
        (11, 30, false),
        (11, 45, false),
        (12, 0, false),
        (13, 5, false),
        (13, 20, false),
        (13, 35, false),
        (13, 50, false),
        (14, 5, false),
        (14, 20, false),
        (14, 35, false),
        (14, 50, false),
        (15, 5, false),
        (15, 20, false),
        (15, 35, false),
        (15, 50, false),
        (16, 0, true),
        (16, 8, true),
    ];
    const US_SLOTS: [(u32, u32, bool); 34] = [
        (8, 0, true),
        (8, 30, true),
        (9, 0, true),
        (9, 25, true),
        (9, 30, false),
        (9, 45, false),
        (10, 0, false),
        (10, 15, false),
        (10, 30, false),
        (10, 45, false),
        (11, 0, false),
        (11, 15, false),
        (11, 30, false),
        (11, 45, false),
        (12, 0, false),
        (12, 15, false),
        (12, 30, false),
        (12, 45, false),
        (13, 0, false),
        (13, 15, false),
        (13, 30, false),
        (13, 45, false),
        (14, 0, false),
        (14, 15, false),
        (14, 30, false),
        (14, 45, false),
        (15, 0, false),
        (15, 15, false),
        (15, 30, false),
        (15, 45, false),
        (16, 0, false),
        (16, 5, true),
        (16, 30, true),
        (17, 0, true),
    ];

    let slots: &[(u32, u32, bool)] = match region {
        MarketRegion::Cn => &CN_SLOTS,
        MarketRegion::Hk => &HK_SLOTS,
        MarketRegion::Us => &US_SLOTS,
    };
    let n_slots = slots.len();
    let pre_count = slots.iter().take_while(|(_, _, ext)| *ext).count();
    let post_count = slots.iter().rev().take_while(|(_, _, ext)| *ext).count();
    let reg_start = pre_count;
    let reg_end = n_slots.saturating_sub(post_count + 1);
    let reg_len = reg_end.saturating_sub(reg_start) + 1;

    let slice_start = daily.len().saturating_sub(trading_days);
    let recent = &daily[slice_start..];
    let mut out = Vec::with_capacity(recent.len() * n_slots);

    for (day_idx, day_bar) in recent.iter().enumerate() {
        let is_last_day = day_idx + 1 == recent.len();
        let day_prefix = day_bar.date.get(..10).unwrap_or(day_bar.date.as_str());

        let (open_v, high_v, low_v, close_v, total_vol) = if is_last_day && let Some(q) = quote {
            let o = q.open.unwrap_or(day_bar.open).to_f64().unwrap_or(0.0);
            let c = q.price.to_f64().unwrap_or(0.0);
            let h = q
                .day_high
                .unwrap_or(day_bar.high)
                .max(q.price)
                .to_f64()
                .unwrap_or(o.max(c));
            let l = q
                .day_low
                .unwrap_or(day_bar.low)
                .min(q.price)
                .to_f64()
                .unwrap_or(o.min(c));
            let v = q.volume.unwrap_or(day_bar.volume);
            (o, h, l, c, v)
        } else {
            (
                day_bar.open.to_f64().unwrap_or(0.0),
                day_bar.high.to_f64().unwrap_or(0.0),
                day_bar.low.to_f64().unwrap_or(0.0),
                day_bar.close.to_f64().unwrap_or(0.0),
                day_bar.volume,
            )
        };

        let prev_close = if day_idx > 0 {
            recent[day_idx - 1].close.to_f64().unwrap_or(open_v)
        } else if slice_start > 0 {
            daily[slice_start - 1].close.to_f64().unwrap_or(open_v)
        } else {
            open_v
        };

        let bullish = close_v >= open_v;
        let mid1_t = (reg_len / 4).max(1);
        let mid2_t = ((reg_len * 3) / 4).max(mid1_t + 1);
        let (mid1_p, mid2_p) = if bullish {
            (low_v, high_v)
        } else {
            (high_v, low_v)
        };

        let pre_vol_budget = ((total_vol as f64) * 0.04).round() as i64;
        let post_vol_budget = ((total_vol as f64) * 0.05).round() as i64;
        let reg_vol_budget = total_vol
            .saturating_sub(pre_vol_budget + post_vol_budget)
            .max(0);
        let reg_base_vol = (reg_vol_budget / reg_len.max(1) as i64).max(1);
        let mut assigned_vol = 0i64;
        let mut prev_pt = prev_close;

        for (slot_idx, &(hh, mm, is_ext)) in slots.iter().enumerate() {
            let ts = format!("{day_prefix} {hh:02}:{mm:02}:00");
            let target_p = if slot_idx < reg_start {
                // 开盘前竞价/盘前：从昨收平滑过渡至今日开盘价
                let frac = (slot_idx + 1) as f64 / pre_count.max(1) as f64;
                prev_close + (open_v - prev_close) * frac
            } else if slot_idx > reg_end {
                // 收盘后竞价/盘后：围绕收盘价微幅波动并收敛至收盘价
                let p_idx = slot_idx - reg_end;
                if slot_idx + 1 == n_slots {
                    close_v
                } else {
                    let wave = ((p_idx as f64) * 1.3).sin() * ((high_v - low_v) * 0.025);
                    (close_v + wave).clamp(low_v, high_v)
                }
            } else {
                let r = slot_idx - reg_start;
                if r == 0 {
                    open_v
                } else if r + 1 == reg_len {
                    close_v
                } else if r <= mid1_t {
                    let frac = r as f64 / mid1_t as f64;
                    open_v + (mid1_p - open_v) * frac
                } else if r <= mid2_t {
                    let frac = (r - mid1_t) as f64 / (mid2_t - mid1_t).max(1) as f64;
                    let wave = ((r as f64) * 1.1).sin() * ((high_v - low_v) * 0.055);
                    (mid1_p + (mid2_p - mid1_p) * frac + wave).clamp(low_v, high_v)
                } else {
                    let frac = (r - mid2_t) as f64 / (reg_len - 1 - mid2_t).max(1) as f64;
                    mid2_p + (close_v - mid2_p) * frac
                }
            };

            let slot_vol = if slot_idx + 1 == n_slots {
                total_vol.saturating_sub(assigned_vol).max(0)
            } else if slot_idx < reg_start {
                // 集合竞价量能集中在开盘前最后一个撮合点
                let v = if slot_idx + 1 == reg_start {
                    pre_vol_budget
                } else {
                    0
                };
                assigned_vol += v;
                v
            } else if is_ext {
                let v = (post_vol_budget / post_count.max(1) as i64).max(0);
                let capped = v.min(total_vol.saturating_sub(assigned_vol).max(0));
                assigned_vol += capped;
                capped
            } else {
                let r = slot_idx - reg_start;
                let u_weight = if r < 3 || r + 3 >= reg_len {
                    1.35
                } else {
                    0.85
                };
                let v = ((reg_base_vol as f64) * u_weight).round() as i64;
                let capped = v.min(total_vol.saturating_sub(assigned_vol).max(0));
                assigned_vol += capped;
                capped
            };

            let close_dec = Decimal::from_f64_retain(target_p)
                .unwrap_or(Decimal::ZERO)
                .round_dp(3);
            let open_dec = Decimal::from_f64_retain(prev_pt)
                .unwrap_or(close_dec)
                .round_dp(3);
            let high_dec = open_dec.max(close_dec);
            let low_dec = open_dec.min(close_dec);
            let chg = target_p - prev_close;
            let chg_pct = if prev_close > 0.0 {
                chg / prev_close * 100.0
            } else {
                0.0
            };

            out.push(Candle {
                date: ts,
                open: open_dec,
                high: high_dec,
                low: low_dec,
                close: close_dec,
                volume: slot_vol,
                change: Decimal::from_f64_retain(chg).map(|d| d.round_dp(3)),
                change_percent: Some(chg_pct),
            });
            prev_pt = target_p;
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_candle(day: usize, o: f64, h: f64, l: f64, c: f64, v: i64) -> Candle {
        Candle {
            date: format!("2026-01-{:02}", day + 1),
            open: Decimal::from_f64_retain(o).unwrap(),
            high: Decimal::from_f64_retain(h).unwrap(),
            low: Decimal::from_f64_retain(l).unwrap(),
            close: Decimal::from_f64_retain(c).unwrap(),
            volume: v,
            change: None,
            change_percent: None,
        }
    }

    #[test]
    fn sma_10_and_kdj_produce_deterministic_aligned_outputs() {
        let rising: Vec<Candle> = (0..15)
            .map(|i| {
                let base = 10.0 + i as f64;
                mk_candle(
                    i,
                    base - 0.3,
                    base + 0.5,
                    base - 0.5,
                    base,
                    1_000 + i as i64 * 100,
                )
            })
            .collect();

        let snap = calculate_technical_indicators("600900.SS", &rising);
        assert_eq!(snap.sma_10.len(), 15);
        assert!(snap.sma_10[8].is_none());
        let expected_sma10_at_9 = (10..=19).map(|v| v as f64).sum::<f64>() / 10.0;
        assert!((snap.sma_10[9].unwrap() - expected_sma10_at_9).abs() < 1e-6);
        assert!(snap.latest_summary.sma_10.is_some());

        assert_eq!(snap.kdj_k.len(), 15);
        assert_eq!(snap.kdj_d.len(), 15);
        assert_eq!(snap.kdj_j.len(), 15);
        assert!(snap.kdj_k[7].is_none());
        let k_last = snap.latest_summary.kdj_k.unwrap();
        let d_last = snap.latest_summary.kdj_d.unwrap();
        let j_last = snap.latest_summary.kdj_j.unwrap();
        assert!(k_last > 70.0 && k_last <= 100.0);
        assert!(d_last > 50.0 && d_last < k_last);
        assert!((j_last - (3.0 * k_last - 2.0 * d_last)).abs() < 1e-9);

        // 平盘序列 RSV 退化为 50.0 中性值，不产生 NaN
        let flat: Vec<Candle> = (0..12)
            .map(|i| mk_candle(i, 31.0, 31.0, 31.0, 31.0, 500))
            .collect();
        let (fk, fd, fj) = kdj(&flat, 9);
        assert!((fk[11].unwrap() - 50.0).abs() < 1e-9);
        assert!((fd[11].unwrap() - 50.0).abs() < 1e-9);
        assert!((fj[11].unwrap() - 50.0).abs() < 1e-9);
    }

    #[test]
    fn synthesize_intraday_for_market_respects_breaks_and_extended_sessions() {
        let daily = vec![
            mk_candle(0, 40.0, 41.0, 39.5, 40.5, 100_000),
            mk_candle(1, 40.8, 42.0, 40.2, 41.5, 120_000),
        ];

        // A股：含集合竞价，不含 11:31~12:59 午休
        let cn = synthesize_intraday_for_market(&daily, None, 1, MarketRegion::Cn);
        assert_eq!(cn.len(), 30);
        assert!(cn.iter().any(|c| c.date.ends_with("09:15:00")));
        assert!(cn.iter().any(|c| c.date.ends_with("14:57:00")));
        assert!(cn.iter().all(|c| {
            let hm = &c.date[11..16];
            hm <= "11:30" || hm >= "13:00"
        }));

        // 港股：含开市前/收市竞价，不含 12:01~12:59 午休
        let hk = synthesize_intraday_for_market(&daily, None, 1, MarketRegion::Hk);
        assert_eq!(hk.len(), 28);
        assert!(hk.iter().any(|c| c.date.ends_with("09:00:00")));
        assert!(hk.iter().any(|c| c.date.ends_with("16:08:00")));
        assert!(hk.iter().all(|c| {
            let hm = &c.date[11..16];
            hm <= "12:00" || hm >= "13:00"
        }));

        // 美股：含盘前/盘后
        let us = synthesize_intraday_for_market(&daily, None, 1, MarketRegion::Us);
        assert_eq!(us.len(), 34);
        assert!(us.iter().any(|c| c.date.ends_with("08:00:00")));
        assert!(us.iter().any(|c| c.date.ends_with("17:00:00")));
    }
}
