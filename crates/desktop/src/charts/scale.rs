use gpui_kit::{
    App, BorderStyle, Bounds, Corners, Edges, Font, FontFeatures, FontStyle, FontWeight, Hsla,
    Pixels, Point, ShapedLine, SharedString, Size, TextAlign, TextRun, Window, fill, px, quad,
    transparent_black,
};
use rust_decimal::prelude::ToPrimitive;

use folio_finance::Candle;

use crate::theme;

#[derive(Debug, Clone, Copy)]
pub struct CandleF64 {
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: i64,
}

impl CandleF64 {
    pub fn from_candle(c: &Candle) -> Self {
        Self {
            open: c.open.to_f64().unwrap_or(0.0),
            high: c.high.to_f64().unwrap_or(0.0),
            low: c.low.to_f64().unwrap_or(0.0),
            close: c.close.to_f64().unwrap_or(0.0),
            volume: c.volume,
        }
    }
}

pub fn extract_candles_f64(candles: &[Candle]) -> Vec<CandleF64> {
    candles.iter().map(CandleF64::from_candle).collect()
}

pub const DEFAULT_RIGHT_OFFSET_BARS: f32 = 4.0;
pub const MIN_VISIBLE_BARS: usize = 15;
pub const MAX_VISIBLE_BARS: usize = 360;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CandleStyle {
    #[default]
    Solid,
    Hollow,
    Area,
}

impl CandleStyle {
    pub const ALL: [Self; 3] = [Self::Solid, Self::Hollow, Self::Area];

    pub fn label(self) -> &'static str {
        match self {
            Self::Solid => "实心",
            Self::Hollow => "空心",
            Self::Area => "面积",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PriceScaleMode {
    #[default]
    Linear,
    Percent,
    Log,
}

impl PriceScaleMode {
    pub const ALL: [Self; 3] = [Self::Linear, Self::Percent, Self::Log];

    pub fn label(self) -> &'static str {
        match self {
            Self::Linear => "线性",
            Self::Percent => "%",
            Self::Log => "对数",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RangePreset {
    M1,
    M3,
    M6,
    Y1,
    All,
}

impl RangePreset {
    pub const ALL: [Self; 5] = [Self::M1, Self::M3, Self::M6, Self::Y1, Self::All];

    pub fn label(self) -> &'static str {
        match self {
            Self::M1 => "1月",
            Self::M3 => "3月",
            Self::M6 => "6月",
            Self::Y1 => "1年",
            Self::All => "全部",
        }
    }

    pub fn bars(self) -> usize {
        match self {
            Self::M1 => 22,
            Self::M3 => 66,
            Self::M6 => 132,
            Self::Y1 => 250,
            Self::All => MAX_VISIBLE_BARS,
        }
    }
}

#[derive(Debug, Clone)]
pub struct PriceTick {
    #[allow(dead_code)]
    pub value: f64,
    pub y_frac: f32,
    pub label: String,
}

#[derive(Debug, Clone, Copy)]
pub struct PriceScale {
    pub mode: PriceScaleMode,
    pub base_price: f64,
    pub coord_min: f64,
    pub coord_max: f64,
}

impl PriceScale {
    pub fn from_range(
        data_min: f64,
        data_max: f64,
        mode: PriceScaleMode,
        base_price: f64,
        margin_top: f64,
        margin_bottom: f64,
    ) -> Self {
        let safe_base = if base_price.is_finite() && base_price > 1e-6 {
            base_price
        } else {
            data_min.abs().max(1.0)
        };
        let lo_raw = if data_min.is_finite() { data_min } else { 0.0 };
        let hi_raw = if data_max.is_finite() {
            data_max.max(lo_raw)
        } else {
            lo_raw + 1.0
        };

        let mut t_min = transform_value(lo_raw, mode, safe_base);
        let mut t_max = transform_value(hi_raw, mode, safe_base);
        if !t_min.is_finite() || !t_max.is_finite() {
            t_min = 0.0;
            t_max = 1.0;
        }
        if (t_max - t_min).abs() < 1e-6 {
            let pad = match mode {
                PriceScaleMode::Percent => 1.0,
                PriceScaleMode::Log => 0.05,
                PriceScaleMode::Linear => (t_max.abs() * 0.02).max(0.5),
            };
            t_min -= pad;
            t_max += pad;
        }

        let m_top = margin_top.clamp(0.0, 0.35);
        let m_bot = margin_bottom.clamp(0.0, 0.35);
        let avail = (1.0 - m_top - m_bot).max(0.2);
        let raw_span = (t_max - t_min).max(1e-6);
        let coord_max = t_max + raw_span * (m_top / avail);
        let coord_min = t_min - raw_span * (m_bot / avail);

        Self {
            mode,
            base_price: safe_base,
            coord_min,
            coord_max,
        }
    }

    pub fn value_to_frac(&self, price: f64) -> f32 {
        let t = transform_value(price, self.mode, self.base_price);
        let span = (self.coord_max - self.coord_min).max(1e-9);
        ((self.coord_max - t) / span).clamp(0.0, 1.0) as f32
    }

    pub fn value_to_y(&self, price: f64, top: Pixels, height: Pixels) -> Pixels {
        top + height * self.value_to_frac(price)
    }

    pub fn y_to_value(&self, y: Pixels, top: Pixels, height: Pixels) -> f64 {
        if height <= px(0.0) {
            return inverse_transform(
                (self.coord_min + self.coord_max) * 0.5,
                self.mode,
                self.base_price,
            );
        }
        let frac = ((y - top) / height).clamp(0.0, 1.0) as f64;
        let t = self.coord_max - frac * (self.coord_max - self.coord_min);
        inverse_transform(t, self.mode, self.base_price)
    }

    pub fn format_label(&self, price: f64, currency_symbol: &str) -> String {
        if !price.is_finite() {
            return theme::EMPTY_VALUE.to_string();
        }
        match self.mode {
            PriceScaleMode::Percent => {
                let pct = (price - self.base_price) / self.base_price.max(1e-6) * 100.0;
                format!("{pct:+.2}%")
            }
            PriceScaleMode::Linear | PriceScaleMode::Log => {
                let abs = price.abs();
                if abs >= 1000.0 {
                    format!("{currency_symbol}{price:.1}")
                } else if abs >= 1.0 {
                    format!("{currency_symbol}{price:.2}")
                } else {
                    format!("{currency_symbol}{price:.3}")
                }
            }
        }
    }

    pub fn nice_ticks(&self, target_count: usize, currency_symbol: &str) -> Vec<PriceTick> {
        let count = target_count.max(2);
        let mut ticks = Vec::new();

        match self.mode {
            PriceScaleMode::Linear | PriceScaleMode::Percent => {
                let span = (self.coord_max - self.coord_min).max(1e-9);
                let step = nice_step(span / count as f64);
                let start = (self.coord_min / step).ceil() * step;
                let mut v = start;
                let mut guard = 0usize;
                while v <= self.coord_max + step * 1e-6 && guard < 32 {
                    let y_frac = ((self.coord_max - v) / span) as f32;
                    if (0.04..=0.96).contains(&y_frac) {
                        let price = inverse_transform(v, self.mode, self.base_price);
                        ticks.push(PriceTick {
                            value: price,
                            y_frac,
                            label: self.format_label(price, currency_symbol),
                        });
                    }
                    v += step;
                    guard += 1;
                }
            }
            PriceScaleMode::Log => {
                let lo_p = inverse_transform(self.coord_min, self.mode, self.base_price).max(1e-6);
                let hi_p =
                    inverse_transform(self.coord_max, self.mode, self.base_price).max(lo_p + 1e-6);
                let span_p = hi_p - lo_p;
                let step = nice_step(span_p / count as f64);
                let start = (lo_p / step).ceil() * step;
                let mut p = start;
                let mut guard = 0usize;
                while p <= hi_p + step * 1e-6 && guard < 32 {
                    if p > 0.0 {
                        let y_frac = self.value_to_frac(p);
                        if (0.04..=0.96).contains(&y_frac) {
                            ticks.push(PriceTick {
                                value: p,
                                y_frac,
                                label: self.format_label(p, currency_symbol),
                            });
                        }
                    }
                    p += step;
                    guard += 1;
                }
            }
        }

        // 确保刻度按从上到下（y_frac 升序）排列
        ticks.sort_by(|a, b| a.y_frac.total_cmp(&b.y_frac));
        if ticks.len() < 2 {
            // 回退到均匀分布
            ticks.clear();
            let span = (self.coord_max - self.coord_min).max(1e-9);
            for i in 1..count {
                let y_frac = i as f32 / count as f32;
                let t = self.coord_max - (y_frac as f64) * span;
                let price = inverse_transform(t, self.mode, self.base_price);
                ticks.push(PriceTick {
                    value: price,
                    y_frac,
                    label: self.format_label(price, currency_symbol),
                });
            }
        }
        ticks
    }
}

fn transform_value(price: f64, mode: PriceScaleMode, base_price: f64) -> f64 {
    match mode {
        PriceScaleMode::Linear => price,
        PriceScaleMode::Percent => (price - base_price) / base_price.max(1e-6) * 100.0,
        PriceScaleMode::Log => price.max(1e-6).ln(),
    }
}

fn inverse_transform(coord: f64, mode: PriceScaleMode, base_price: f64) -> f64 {
    match mode {
        PriceScaleMode::Linear => coord,
        PriceScaleMode::Percent => base_price * (1.0 + coord / 100.0),
        PriceScaleMode::Log => coord.clamp(-20.0, 20.0).exp(),
    }
}

pub fn nice_step(raw_step: f64) -> f64 {
    if !raw_step.is_finite() || raw_step <= 0.0 {
        return 1.0;
    }
    let exp = raw_step.log10().floor();
    let mag = 10_f64.powf(exp);
    let frac = raw_step / mag;
    let nice_frac = if frac <= 1.0 {
        1.0
    } else if frac <= 2.0 {
        2.0
    } else if frac <= 2.5 {
        2.5
    } else if frac <= 5.0 {
        5.0
    } else {
        10.0
    };
    nice_frac * mag
}

pub fn compute_right_offset(pan_offset: usize, is_intraday: bool, visible_count: usize) -> f32 {
    if !is_intraday && pan_offset == 0 && visible_count >= 10 {
        DEFAULT_RIGHT_OFFSET_BARS
    } else {
        0.0
    }
}

#[derive(Debug, Clone, Copy)]
pub struct TimeScale {
    pub count: usize,
    pub right_offset: f32,
}

impl TimeScale {
    pub fn total_slots(&self) -> f32 {
        (self.count as f32 + self.right_offset).max(1.0)
    }

    pub fn slot_width(&self, width: Pixels) -> Pixels {
        width / self.total_slots()
    }

    pub fn bar_center_x(&self, idx: usize, left: Pixels, width: Pixels) -> Pixels {
        if self.count <= 1 && self.right_offset <= 0.0 {
            left + width * 0.5
        } else {
            left + self.slot_width(width) * (idx as f32 + 0.5)
        }
    }

    pub fn x_to_bar_index(&self, mouse_x: Pixels, left: Pixels, width: Pixels) -> Option<usize> {
        if self.count == 0 || width <= px(1.0) {
            return None;
        }
        let slot_w = self.slot_width(width);
        if slot_w <= px(0.0) {
            return None;
        }
        let rel = (mouse_x - left) / slot_w;
        let idx = rel.floor() as isize;
        Some(idx.clamp(0, self.count.saturating_sub(1) as isize) as usize)
    }
}

#[derive(Debug, Clone)]
pub struct TimeTick {
    pub idx: usize,
    pub label: String,
    pub is_major: bool,
}

pub fn compute_time_ticks(
    candles: &[Candle],
    is_monthly: bool,
    is_intraday: bool,
    is_five_day: bool,
    max_ticks: usize,
) -> Vec<TimeTick> {
    let n = candles.len();
    if n == 0 {
        return Vec::new();
    }

    if is_intraday {
        if is_five_day {
            let mut ticks = Vec::new();
            let mut last_day = "";
            for (idx, c) in candles.iter().enumerate() {
                let day = c.date.get(..10).unwrap_or(c.date.as_str());
                if day != last_day {
                    let short = if day.len() >= 10 { &day[5..10] } else { day };
                    ticks.push(TimeTick {
                        idx,
                        label: short.to_string(),
                        is_major: true,
                    });
                    last_day = day;
                }
            }
            return ticks;
        }

        // 单日分时：优先整点/半点，否则均匀采样
        let mut candidates = Vec::new();
        for (idx, c) in candles.iter().enumerate() {
            if c.date.len() >= 16 {
                let hm = &c.date[11..16];
                if hm.ends_with(":00") || hm.ends_with(":30") {
                    candidates.push((idx, hm.to_string()));
                }
            }
        }
        let target = max_ticks.max(2);
        if candidates.len() >= 3 {
            let min_gap = (n / target).max(1);
            let mut out = Vec::new();
            let mut last_idx: Option<usize> = None;
            for (idx, lbl) in candidates {
                if last_idx.is_none_or(|li| idx.saturating_sub(li) >= min_gap) {
                    out.push(TimeTick {
                        idx,
                        label: lbl,
                        is_major: false,
                    });
                    last_idx = Some(idx);
                }
            }
            if !out.is_empty() {
                return out;
            }
        }
        let step = (n.saturating_sub(1) / target.saturating_sub(1).max(1)).max(1);
        let mut out = Vec::new();
        let mut i = 0usize;
        while i < n {
            let lbl = if candles[i].date.len() >= 16 {
                candles[i].date[11..16].to_string()
            } else {
                candles[i].date.clone()
            };
            out.push(TimeTick {
                idx: i,
                label: lbl,
                is_major: false,
            });
            i += step;
        }
        return out;
    }

    // K 线模式：按 TradingView 权重逻辑优先跨年，其次跨月
    let target = max_ticks.max(2);
    let min_gap = (n / target).max(1);

    let mut weighted: Vec<(usize, u8, String)> = Vec::new();
    let mut prev_year = "";
    let mut prev_month = "";
    for (idx, c) in candles.iter().enumerate() {
        let year = c.date.get(..4).unwrap_or("");
        let month = c.date.get(5..7).unwrap_or("");
        if idx > 0 && year != prev_year && !year.is_empty() {
            weighted.push((idx, 2, year.to_string()));
        } else if idx > 0 && month != prev_month && !month.is_empty() {
            let lbl = if is_monthly && year.len() == 4 {
                format!("{}-{}", &year[2..4], month)
            } else {
                format!("{month}月")
            };
            weighted.push((idx, 1, lbl));
        }
        prev_year = year;
        prev_month = month;
    }

    let mut selected: Vec<TimeTick> = Vec::new();
    // 先选高权重（跨年）
    for (idx, weight, lbl) in weighted.iter().filter(|(_, w, _)| *w == 2) {
        if selected.iter().all(|t| t.idx.abs_diff(*idx) >= min_gap) {
            selected.push(TimeTick {
                idx: *idx,
                label: lbl.clone(),
                is_major: *weight == 2,
            });
        }
    }
    // 再补次权重（跨月）
    for (idx, _weight, lbl) in weighted.iter().filter(|(_, w, _)| *w == 1) {
        if selected.len() >= target + 2 {
            break;
        }
        if selected.iter().all(|t| t.idx.abs_diff(*idx) >= min_gap) {
            selected.push(TimeTick {
                idx: *idx,
                label: lbl.clone(),
                is_major: false,
            });
        }
    }

    selected.sort_by_key(|t| t.idx);

    if selected.len() < 2 {
        selected.clear();
        let count_labels = target.min(n).max(1);
        for k in 0..count_labels {
            let idx = if count_labels == 1 {
                0
            } else {
                (k * (n - 1)) / (count_labels - 1)
            };
            let d = &candles[idx].date;
            let lbl = if is_monthly {
                d.get(..7).unwrap_or(d.as_str()).to_string()
            } else {
                d.get(5..10).unwrap_or(d.as_str()).to_string()
            };
            selected.push(TimeTick {
                idx,
                label: lbl,
                is_major: false,
            });
        }
    }

    selected
}

/// 光标锚定比例缩放：缩放前后光标所指 K 线相对于右边缘的位置尽量保持不变。
pub fn zoom_viewport_around_cursor(
    visible_bars: usize,
    pan_offset: usize,
    total_bars: usize,
    delta_y: f32,
    cursor_frac_x: f32,
) -> (usize, usize) {
    let max_vis = MAX_VISIBLE_BARS.min(total_bars.max(MIN_VISIBLE_BARS));
    let old_vis = visible_bars.clamp(MIN_VISIBLE_BARS, max_vis);
    let old_take = old_vis.min(total_bars.max(1));

    let next_vis = if delta_y > 0.0 {
        let scaled = (old_vis as f32 * 0.86).round() as usize;
        scaled.min(old_vis.saturating_sub(2))
    } else if delta_y < 0.0 {
        let scaled = (old_vis as f32 * 1.16).round() as usize;
        scaled.max(old_vis + 2)
    } else {
        old_vis
    }
    .clamp(MIN_VISIBLE_BARS, max_vis);

    let new_take = next_vis.min(total_bars.max(1));
    let max_pan = total_bars.saturating_sub(new_take);

    let frac = cursor_frac_x.clamp(0.05, 0.95);
    let anchor_from_right = pan_offset as f32 + (1.0 - frac) * old_take as f32;
    let raw_pan = (anchor_from_right - (1.0 - frac) * new_take as f32).round() as isize;
    let new_pan = raw_pan.clamp(0, max_pan as isize) as usize;

    (next_vis, new_pan)
}

/// 累积高频滚轮/触控板微粒增量，异号时立即重置，达到阈值时触发一次缩放步进。
pub fn accumulate_zoom_step(accum: &mut f32, delta_y: f32) -> Option<f32> {
    const ZOOM_STEP_THRESHOLD: f32 = 12.0;
    if delta_y.abs() < 0.01 {
        return None;
    }
    if (*accum > 0.0 && delta_y < 0.0) || (*accum < 0.0 && delta_y > 0.0) {
        *accum = 0.0;
    }
    *accum += delta_y;
    if accum.abs() >= ZOOM_STEP_THRESHOLD {
        let out = *accum;
        *accum = 0.0;
        Some(out)
    } else {
        None
    }
}

fn dashed_segments(start: f32, end: f32, dash: f32, gap: f32) -> Vec<(f32, f32)> {
    if end <= start {
        return Vec::new();
    }
    let dash = dash.max(1.0);
    let gap = gap.max(1.0);
    let step = dash + gap;
    let mut out = Vec::new();
    let mut pos = start;
    while pos < end {
        let seg_end = (pos + dash).min(end);
        let seg_len = seg_end - pos;
        if seg_len > 0.0 {
            out.push((pos, seg_len));
        }
        pos += step;
    }
    out
}

pub fn paint_dashed_h_line(
    x_start: Pixels,
    x_end: Pixels,
    y: Pixels,
    dash: Pixels,
    gap: Pixels,
    color: Hsla,
    window: &mut Window,
) {
    let start = f32::from(x_start);
    let end = f32::from(x_end);
    if end <= start {
        return;
    }
    let y_snap = px(f32::from(y).round());
    for (seg_x, seg_w) in dashed_segments(start, end, f32::from(dash), f32::from(gap)) {
        window.paint_quad(fill(
            Bounds {
                origin: Point {
                    x: px(seg_x),
                    y: y_snap,
                },
                size: Size {
                    width: px(seg_w),
                    height: px(1.0),
                },
            },
            color,
        ));
    }
}

pub fn paint_dashed_v_line(
    x: Pixels,
    y_start: Pixels,
    y_end: Pixels,
    dash: Pixels,
    gap: Pixels,
    color: Hsla,
    window: &mut Window,
) {
    let start = f32::from(y_start);
    let end = f32::from(y_end);
    if end <= start {
        return;
    }
    let x_snap = px(f32::from(x).round());
    for (seg_y, seg_h) in dashed_segments(start, end, f32::from(dash), f32::from(gap)) {
        window.paint_quad(fill(
            Bounds {
                origin: Point {
                    x: x_snap,
                    y: px(seg_y),
                },
                size: Size {
                    width: px(1.0),
                    height: px(seg_h),
                },
            },
            color,
        ));
    }
}

fn make_mono_font(weight: FontWeight) -> Font {
    Font {
        family: theme::mono_font(),
        features: FontFeatures::default(),
        fallbacks: None,
        weight,
        style: FontStyle::Normal,
    }
}

pub fn measure_canvas_text(
    text: &str,
    font_size: Pixels,
    weight: FontWeight,
    color: Hsla,
    window: &Window,
) -> ShapedLine {
    let shared = SharedString::from(text.to_string());
    let run = TextRun {
        len: shared.len(),
        font: make_mono_font(weight),
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window
        .text_system()
        .shape_line(shared, font_size, &[run], None)
}

pub fn paint_shaped_line(
    shaped: &ShapedLine,
    font_size: Pixels,
    origin: Point<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let _ = shaped.paint(origin, font_size * 1.25, TextAlign::Left, None, window, cx);
}

#[allow(clippy::too_many_arguments)]
pub fn paint_axis_pill(
    bounds: Bounds<Pixels>,
    text: &str,
    font_size: Pixels,
    weight: FontWeight,
    bg: Hsla,
    fg: Hsla,
    border_color: Option<Hsla>,
    right_align: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let (bw, bc) = match border_color {
        Some(c) => (px(1.0), c),
        None => (px(0.0), transparent_black()),
    };
    window.paint_quad(quad(
        bounds,
        Corners::all(px(3.0)),
        bg,
        Edges::all(bw),
        bc,
        BorderStyle::Solid,
    ));

    let shaped = measure_canvas_text(text, font_size, weight, fg, window);
    let line_h = font_size * 1.25;
    let text_y = bounds.origin.y + (bounds.size.height - line_h) * 0.5;
    let text_x = if right_align {
        (bounds.origin.x + bounds.size.width - shaped.width - px(5.0))
            .max(bounds.origin.x + px(3.0))
    } else {
        bounds.origin.x + (bounds.size.width - shaped.width) * 0.5
    };
    let _ = shaped.paint(
        Point {
            x: text_x,
            y: text_y,
        },
        line_h,
        TextAlign::Left,
        None,
        window,
        cx,
    );
}

pub fn paint_circle_dot(
    center: Point<Pixels>,
    radius: Pixels,
    fill_color: Hsla,
    halo_color: Option<Hsla>,
    window: &mut Window,
) {
    if let Some(halo) = halo_color {
        let hr = radius + px(3.0);
        window.paint_quad(quad(
            Bounds {
                origin: Point {
                    x: center.x - hr,
                    y: center.y - hr,
                },
                size: Size {
                    width: hr * 2.0,
                    height: hr * 2.0,
                },
            },
            Corners::all(hr),
            halo,
            Edges::all(px(0.0)),
            transparent_black(),
            BorderStyle::Solid,
        ));
    }
    window.paint_quad(quad(
        Bounds {
            origin: Point {
                x: center.x - radius,
                y: center.y - radius,
            },
            size: Size {
                width: radius * 2.0,
                height: radius * 2.0,
            },
        },
        Corners::all(radius),
        fill_color,
        Edges::all(px(0.0)),
        transparent_black(),
        BorderStyle::Solid,
    ));
}

pub fn paint_watermark(
    plot_bounds: Bounds<Pixels>,
    symbol: &str,
    subtitle: &str,
    window: &mut Window,
    cx: &mut App,
) {
    if symbol.is_empty()
        || plot_bounds.size.width < px(160.0)
        || plot_bounds.size.height < px(120.0)
    {
        return;
    }
    let wm_color = theme::chart_watermark();
    let title_size = px(44.0);
    let sub_size = px(15.0);
    let title_shaped = measure_canvas_text(symbol, title_size, FontWeight::BOLD, wm_color, window);
    let sub_shaped = measure_canvas_text(subtitle, sub_size, FontWeight::MEDIUM, wm_color, window);

    let title_h = title_size * 1.15;
    let sub_h = sub_size * 1.25;
    let total_h = title_h + sub_h + px(4.0);
    let center_x = plot_bounds.origin.x + plot_bounds.size.width * 0.5;
    let start_y = plot_bounds.origin.y + (plot_bounds.size.height - total_h) * 0.5;

    let _ = title_shaped.paint(
        Point {
            x: center_x - title_shaped.width * 0.5,
            y: start_y,
        },
        title_h,
        TextAlign::Left,
        None,
        window,
        cx,
    );
    let _ = sub_shaped.paint(
        Point {
            x: center_x - sub_shaped.width * 0.5,
            y: start_y + title_h + px(4.0),
        },
        sub_h,
        TextAlign::Left,
        None,
        window,
        cx,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal::Decimal;

    fn make_candle(date: &str, close: i64) -> Candle {
        let p = Decimal::from(close);
        Candle {
            date: date.to_string(),
            open: p,
            high: p + Decimal::ONE,
            low: (p - Decimal::ONE).max(Decimal::ONE),
            close: p,
            volume: 1000,
            change: None,
            change_percent: None,
        }
    }

    #[test]
    fn price_scale_linear_percent_log_roundtrip_and_nice_ticks() {
        for mode in PriceScaleMode::ALL {
            let scale = PriceScale::from_range(100.0, 200.0, mode, 120.0, 0.12, 0.08);
            let top = px(10.0);
            let h = px(300.0);

            for p in [105.0, 120.0, 150.0, 195.0] {
                let y = scale.value_to_y(p, top, h);
                let back = scale.y_to_value(y, top, h);
                let tol = match mode {
                    PriceScaleMode::Log => 0.25,
                    _ => 0.05,
                };
                assert!((back - p).abs() < tol, "mode={mode:?} p={p} back={back}");
            }

            let ticks = scale.nice_ticks(5, "$");
            assert!(ticks.len() >= 2, "mode={mode:?} ticks={ticks:?}");
            for pair in ticks.windows(2) {
                assert!(
                    pair[0].y_frac < pair[1].y_frac,
                    "ticks not sorted ascending by y_frac: {ticks:?}"
                );
            }
            if mode == PriceScaleMode::Percent {
                assert!(ticks.iter().all(|t| t.label.ends_with('%')));
            } else {
                assert!(ticks.iter().all(|t| t.label.starts_with('$')));
            }
        }
    }

    #[test]
    fn price_scale_log_guards_non_positive_values() {
        let scale = PriceScale::from_range(-5.0, 50.0, PriceScaleMode::Log, 10.0, 0.12, 0.08);
        let frac = scale.value_to_frac(0.0);
        assert!(frac.is_finite());
        let ticks = scale.nice_ticks(5, "$");
        assert!(!ticks.is_empty());
    }

    #[test]
    fn time_scale_inverse_with_and_without_right_offset() {
        for right_offset in [0.0_f32, DEFAULT_RIGHT_OFFSET_BARS] {
            let ts = TimeScale {
                count: 60,
                right_offset,
            };
            let left = px(12.0);
            let width = px(640.0);
            for idx in [0usize, 1, 29, 59] {
                let cx = ts.bar_center_x(idx, left, width);
                assert_eq!(ts.x_to_bar_index(cx, left, width), Some(idx));
            }
            assert_eq!(ts.x_to_bar_index(left - px(20.0), left, width), Some(0));
            assert_eq!(
                ts.x_to_bar_index(left + width + px(20.0), left, width),
                Some(59)
            );
        }
    }

    #[test]
    fn compute_time_ticks_prioritizes_year_and_month_boundaries() {
        let candles = vec![
            make_candle("2025-11-15", 100),
            make_candle("2025-11-28", 102),
            make_candle("2025-12-01", 104),
            make_candle("2025-12-15", 106),
            make_candle("2025-12-31", 108),
            make_candle("2026-01-02", 110),
            make_candle("2026-01-20", 112),
            make_candle("2026-02-01", 114),
            make_candle("2026-02-18", 116),
            make_candle("2026-03-01", 118),
        ];
        let ticks = compute_time_ticks(&candles, false, false, false, 5);
        assert!(ticks.iter().any(|t| t.is_major && t.label == "2026"));
        assert!(ticks.len() >= 2);
    }

    #[test]
    fn zoom_viewport_around_cursor_keeps_anchor_stable_and_clamps() {
        let total = 300;
        let old_vis = 90;
        let old_pan = 40;
        let cursor = 0.5;
        let (new_vis, new_pan) = zoom_viewport_around_cursor(old_vis, old_pan, total, 12.0, cursor);
        assert!(new_vis < old_vis);
        let old_anchor = old_pan as f32 + (1.0 - cursor) * old_vis as f32;
        let new_anchor = new_pan as f32 + (1.0 - cursor) * new_vis as f32;
        assert!(
            (old_anchor - new_anchor).abs() <= 1.0,
            "anchor drifted: old={old_anchor} new={new_anchor}"
        );

        let (min_vis, min_pan) = zoom_viewport_around_cursor(16, 0, total, 20.0, 0.9);
        assert!(min_vis >= MIN_VISIBLE_BARS);
        assert!(min_pan <= total - min_vis);

        let (max_vis, max_pan) = zoom_viewport_around_cursor(350, 0, 120, -20.0, 0.1);
        assert_eq!(max_vis, 120);
        assert_eq!(max_pan, 0);
    }

    #[test]
    fn accumulate_zoom_step_filters_micro_deltas_and_resets_on_reverse() {
        let mut accum = 0.0_f32;
        assert_eq!(accumulate_zoom_step(&mut accum, 4.0), None);
        assert_eq!(accumulate_zoom_step(&mut accum, 5.0), None);
        // 反向滚动应立即清零重新累积
        assert_eq!(accumulate_zoom_step(&mut accum, -6.0), None);
        assert!((accum + 6.0).abs() < 1e-4);
        assert_eq!(accumulate_zoom_step(&mut accum, -8.0), Some(-14.0));
        assert_eq!(accum, 0.0);
        // 单格大滚轮立即触发
        assert_eq!(accumulate_zoom_step(&mut accum, 18.0), Some(18.0));
    }

    #[test]
    fn dashed_segments_splits_and_clamps_bounds() {
        assert!(dashed_segments(10.0, 10.0, 4.0, 3.0).is_empty());
        assert!(dashed_segments(20.0, 10.0, 4.0, 3.0).is_empty());

        let segs = dashed_segments(0.0, 15.0, 4.0, 3.0);
        assert_eq!(segs, vec![(0.0, 4.0), (7.0, 4.0), (14.0, 1.0)]);

        let clamped = dashed_segments(0.0, 5.0, 0.0, 0.0);
        assert_eq!(clamped, vec![(0.0, 1.0), (2.0, 1.0), (4.0, 1.0)]);
    }
}
