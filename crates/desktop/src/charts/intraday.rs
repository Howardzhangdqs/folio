use std::sync::{Arc, Mutex};

use gpui_kit::{
    Bounds, FontWeight, Hsla, IntoElement, ParentElement, PathBuilder, Pixels, Point, Size, Styled,
    canvas, div, fill, linear_color_stop, linear_gradient, prelude::FluentBuilder as _, px,
};
use rust_decimal::prelude::ToPrimitive;

use folio_finance::{Candle, MarketRegion, TechnicalIndicatorsSnapshot};

use crate::charts::scale::{
    CandleF64, TimeScale, compute_time_ticks, measure_canvas_text, paint_axis_pill,
    paint_circle_dot, paint_dashed_h_line, paint_dashed_v_line, paint_shaped_line, paint_watermark,
};
use crate::charts::sub_chart::{
    SubChartIndicator, SubChartProps, SubIndicatorSelectCallback, render_sub_chart_section,
};
use crate::theme;

const INTRADAY_LEFT_AXIS_W: f32 = 68.0;
const INTRADAY_RIGHT_AXIS_W: f32 = 64.0;
const INTRADAY_PAD_Y: f32 = 12.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TradingSessionKind {
    PreSession,
    Morning,
    Afternoon,
    Regular,
    PostSession,
}

impl TradingSessionKind {
    pub fn is_extended(self) -> bool {
        matches!(self, Self::PreSession | Self::PostSession)
    }

    pub fn label_zh(self, region: MarketRegion) -> &'static str {
        match (region, self) {
            (MarketRegion::Cn, Self::PreSession) => "开盘竞价",
            (MarketRegion::Cn, Self::Morning) => "早盘",
            (MarketRegion::Cn, Self::Afternoon) => "午盘",
            (MarketRegion::Cn, Self::Regular) => "盘中",
            (MarketRegion::Cn, Self::PostSession) => "尾盘竞价",
            (MarketRegion::Hk, Self::PreSession) => "开市竞价",
            (MarketRegion::Hk, Self::Morning) => "早市",
            (MarketRegion::Hk, Self::Afternoon) => "午市",
            (MarketRegion::Hk, Self::Regular) => "盘中",
            (MarketRegion::Hk, Self::PostSession) => "收市竞价",
            (MarketRegion::Us, Self::PreSession) => "盘前",
            (MarketRegion::Us, Self::PostSession) => "盘后",
            (MarketRegion::Us, _) => "盘中",
        }
    }
}

pub fn classify_point_session(date: &str, region: MarketRegion) -> TradingSessionKind {
    let hm = date.get(11..16).unwrap_or("");
    if hm.len() < 5 {
        return TradingSessionKind::Regular;
    }
    match region {
        MarketRegion::Cn => {
            if hm < "09:30" {
                TradingSessionKind::PreSession
            } else if hm <= "11:30" {
                TradingSessionKind::Morning
            } else if hm >= "14:57" {
                TradingSessionKind::PostSession
            } else {
                TradingSessionKind::Afternoon
            }
        }
        MarketRegion::Hk => {
            if hm < "09:30" {
                TradingSessionKind::PreSession
            } else if hm <= "12:00" {
                TradingSessionKind::Morning
            } else if hm >= "16:00" {
                TradingSessionKind::PostSession
            } else {
                TradingSessionKind::Afternoon
            }
        }
        MarketRegion::Us => {
            if hm < "09:30" {
                TradingSessionKind::PreSession
            } else if hm > "16:00" {
                TradingSessionKind::PostSession
            } else {
                TradingSessionKind::Regular
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionDividerKind {
    MiddayBreak,
    SessionBoundary,
    DayBreak,
}

#[derive(Debug, Clone)]
pub struct SessionDivider {
    pub boundary_slot: f32,
    pub kind: SessionDividerKind,
    pub axis_label: Option<&'static str>,
}

#[derive(Debug, Clone)]
pub struct ExtendedBand {
    pub start_slot: f32,
    pub end_slot: f32,
    pub label: &'static str,
}

#[derive(Debug, Clone, Default)]
pub struct IntradaySessionLayout {
    pub dividers: Vec<SessionDivider>,
    pub extended_bands: Vec<ExtendedBand>,
    pub point_sessions: Vec<TradingSessionKind>,
}

pub fn analyze_intraday_sessions(
    points: &[Candle],
    region: MarketRegion,
    is_five_day: bool,
) -> IntradaySessionLayout {
    let mut layout = IntradaySessionLayout::default();
    if points.is_empty() {
        return layout;
    }

    layout.point_sessions = points
        .iter()
        .map(|c| classify_point_session(&c.date, region))
        .collect();

    let mut prev_day = points[0].date.get(..10).unwrap_or("");
    let mut prev_sess = layout.point_sessions[0];

    for i in 1..points.len() {
        let day = points[i].date.get(..10).unwrap_or("");
        let sess = layout.point_sessions[i];

        if day != prev_day {
            if is_five_day {
                layout.dividers.push(SessionDivider {
                    boundary_slot: i as f32,
                    kind: SessionDividerKind::DayBreak,
                    axis_label: None,
                });
            }
        } else if prev_sess == TradingSessionKind::Morning && sess == TradingSessionKind::Afternoon
        {
            let lbl = match region {
                MarketRegion::Cn => Some("11:30/13:00"),
                MarketRegion::Hk => Some("12:00/13:00"),
                MarketRegion::Us => None,
            };
            layout.dividers.push(SessionDivider {
                boundary_slot: i as f32,
                kind: SessionDividerKind::MiddayBreak,
                axis_label: lbl,
            });
        } else if prev_sess.is_extended() != sess.is_extended() {
            layout.dividers.push(SessionDivider {
                boundary_slot: i as f32,
                kind: SessionDividerKind::SessionBoundary,
                axis_label: None,
            });
        }

        prev_day = day;
        prev_sess = sess;
    }

    let mut i = 0usize;
    while i < layout.point_sessions.len() {
        let sess = layout.point_sessions[i];
        if sess.is_extended() {
            let start = i;
            let day = points[i].date.get(..10).unwrap_or("");
            while i + 1 < layout.point_sessions.len()
                && layout.point_sessions[i + 1] == sess
                && points[i + 1].date.get(..10).unwrap_or("") == day
            {
                i += 1;
            }
            let short_lbl = match (region, sess) {
                (MarketRegion::Cn, TradingSessionKind::PreSession) => "竞价",
                (MarketRegion::Cn, TradingSessionKind::PostSession) => "尾竞",
                (MarketRegion::Hk, TradingSessionKind::PreSession) => "竞价",
                (MarketRegion::Hk, TradingSessionKind::PostSession) => "收竞",
                (MarketRegion::Us, TradingSessionKind::PreSession) => "盘前",
                (MarketRegion::Us, TradingSessionKind::PostSession) => "盘后",
                _ => "",
            };
            layout.extended_bands.push(ExtendedBand {
                start_slot: start as f32,
                end_slot: (i + 1) as f32,
                label: short_lbl,
            });
        }
        i += 1;
    }

    layout
}

pub struct IntradayChartProps {
    pub symbol: String,
    pub market_region: MarketRegion,
    pub period_label: &'static str,
    pub currency_symbol: &'static str,
    pub show_vwap: bool,
    pub points: Arc<Vec<Candle>>,
    pub points_f64: Arc<Vec<CandleF64>>,
    pub vwap: Arc<Vec<f64>>,
    pub indicators: Option<Arc<TechnicalIndicatorsSnapshot>>,
    pub prev_close: f64,
    pub is_five_day: bool,
    pub hover_pos: Option<Point<Pixels>>,
    pub hovered_idx: Option<usize>,
    pub plot_bounds_out: Arc<Mutex<Option<Bounds<Pixels>>>>,
    pub sub_indicator: SubChartIndicator,
    pub on_select_sub_indicator: SubIndicatorSelectCallback,
}

/// 按交易日分段计算分时累计均价线（VWAP；若无成交量则回退到算术均值）。
pub fn compute_intraday_vwap(points: &[Candle]) -> Vec<f64> {
    let mut out = Vec::with_capacity(points.len());
    let mut cur_day = "";
    let mut sum_pv = 0.0_f64;
    let mut sum_v = 0.0_f64;
    let mut sum_p = 0.0_f64;
    let mut cnt = 0usize;

    for c in points {
        let day = c.date.get(..10).unwrap_or(c.date.as_str());
        if day != cur_day {
            cur_day = day;
            sum_pv = 0.0;
            sum_v = 0.0;
            sum_p = 0.0;
            cnt = 0;
        }
        let price = c.close.to_f64().unwrap_or(0.0);
        let vol = (c.volume.max(0)) as f64;
        sum_pv += price * vol;
        sum_v += vol;
        sum_p += price;
        cnt += 1;

        let vwap = if sum_v > 0.0 {
            sum_pv / sum_v
        } else {
            sum_p / cnt.max(1) as f64
        };
        out.push(vwap);
    }
    out
}

fn format_compact_vol_local(vol: i64) -> String {
    let vf = vol.max(0) as f64;
    if vf >= 1e8 {
        format!("{:.2}亿", vf / 1e8)
    } else if vf >= 1e4 {
        format!("{:.1}万", vf / 1e4)
    } else {
        format!("{vol}")
    }
}

/// 专业分时 / 五日交互式行情画布：零克隆 Arc + paint_layer 批处理 + 单次文字塑形。
pub fn render_intraday_canvas(props: IntradayChartProps) -> impl IntoElement {
    let IntradayChartProps {
        symbol,
        market_region,
        period_label,
        currency_symbol,
        show_vwap,
        points,
        points_f64,
        vwap,
        indicators,
        prev_close,
        is_five_day,
        hover_pos,
        hovered_idx,
        plot_bounds_out,
        sub_indicator,
        on_select_sub_indicator,
    } = props;

    let n = points.len();
    let base_close = if prev_close > 0.0 {
        prev_close
    } else {
        points_f64
            .first()
            .map(|c| if c.open > 0.0 { c.open } else { c.close })
            .filter(|&v| v > 0.0)
            .unwrap_or(100.0)
    };

    let session_layout = analyze_intraday_sessions(&points, market_region, is_five_day);

    let (top_p, bot_p, max_pct_dev) = if points_f64.is_empty() {
        let dev = base_close * 0.02;
        (base_close + dev, (base_close - dev).max(0.01), 2.0)
    } else {
        let mut max_dev = base_close * 0.004;
        for (idx, c) in points_f64.iter().enumerate() {
            max_dev = max_dev.max((c.close - base_close).abs());
            if show_vwap && let Some(&vw) = vwap.get(idx) {
                max_dev = max_dev.max((vw - base_close).abs());
            }
        }
        let padded_dev = max_dev * 1.12;
        let top = base_close + padded_dev;
        let bot = (base_close - padded_dev).max(0.01);
        let pct = (padded_dev / base_close * 100.0).max(0.01);
        (top, bot, pct)
    };
    let span_p = (top_p - bot_p).max(0.0001);

    let time_scale = TimeScale {
        count: n,
        right_offset: 0.0,
    };
    let time_ticks = compute_time_ticks(&points, false, true, is_five_day, 5);
    let vertical_grid_indices: Vec<usize> = time_ticks
        .iter()
        .map(|t| t.idx)
        .filter(|&idx| idx > 0)
        .collect();

    let fmt_hm = |c: &Candle| -> String {
        if c.date.len() >= 16 {
            c.date[11..16].to_string()
        } else {
            c.date.clone()
        }
    };
    let hover_time_label = hovered_idx.and_then(|idx| points.get(idx)).map(|c| {
        if is_five_day && c.date.len() >= 16 {
            c.date[5..16].to_string()
        } else {
            fmt_hm(c)
        }
    });

    let latest_close = points_f64.last().map(|c| c.close).unwrap_or(base_close);
    let latest_is_gain = latest_close >= base_close;
    let latest_pct = if base_close > 0.0 {
        (latest_close - base_close) / base_close * 100.0
    } else {
        0.0
    };

    let grid_color = theme::chart_grid();
    let mut v_grid_color = grid_color;
    v_grid_color.a *= 0.5;
    let ref_line_color = theme::chart_ref_line();
    let hover_band_color = theme::chart_hover_band();
    let crosshair_color = theme::chart_crosshair();
    let ext_bg_color = theme::chart_extended_session_bg();
    let ext_line_color = theme::chart_extended_line();
    let session_divider_color = theme::chart_session_divider();
    let mut day_divider_color = theme::border_strong();
    day_divider_color.a = 0.5;
    let mut boundary_divider_color = ref_line_color;
    boundary_divider_color.a = 0.35;
    let gain_color = theme::gain_color();
    let loss_color = theme::loss_color();
    let gain_fill_bg = theme::gain_fill();
    let gain_fill_fg = theme::gain_on_fill();
    let loss_fill_bg = theme::loss_fill();
    let loss_fill_fg = theme::loss_on_fill();
    let line_color = theme::text_primary();
    let trend_accent = if latest_is_gain {
        gain_color
    } else {
        loss_color
    };
    let mut area_top_color: Hsla = trend_accent;
    area_top_color.a = if theme::is_dark() { 0.22 } else { 0.16 };
    let mut area_bot_color: Hsla = trend_accent;
    area_bot_color.a = 0.0;
    let mut latest_halo_color: Hsla = trend_accent;
    latest_halo_color.a = 0.28;
    let vwap_color = theme::ma_sma5();
    let focus_dot_color = theme::accent_primary();
    let mut focus_halo_color = focus_dot_color;
    focus_halo_color.a = 0.25;
    let bg_elevated = theme::bg_elevated();
    let border_subtle = theme::border_subtle();
    let border_focus = theme::border_focus();
    let text_primary = theme::text_primary();
    let text_secondary = theme::text_secondary();
    let text_muted = theme::text_muted();
    let accent_bg = theme::accent_bg();
    let accent_text = theme::accent_text();

    // 画布左上角内嵌分时读数图例
    let focus_idx = hovered_idx.filter(|&i| i < n).or_else(|| n.checked_sub(1));
    let legend_overlay = focus_idx.and_then(|idx| {
        let c = points.get(idx)?;
        let cf = points_f64.get(idx)?;
        let vw = vwap.get(idx).copied().unwrap_or(cf.close);
        let p = cf.close;
        let diff = p - base_close;
        let diff_pct = if base_close > 0.0 {
            diff / base_close * 100.0
        } else {
            0.0
        };
        let p_arrow = if diff >= 0.0 { "▲" } else { "▼" };
        let p_color = if diff >= 0.0 { gain_color } else { loss_color };
        let time_disp = if c.date.len() >= 16 {
            &c.date[5..16]
        } else {
            c.date.as_str()
        };
        let sess = session_layout
            .point_sessions
            .get(idx)
            .copied()
            .unwrap_or(TradingSessionKind::Regular);
        let sess_lbl = sess.label_zh(market_region);
        let sess_color = if sess.is_extended() {
            ext_line_color
        } else {
            text_secondary
        };

        Some(
            div()
                .absolute()
                .left(px(8.0))
                .top(px(6.0))
                .px_2()
                .py(px(3.0))
                .rounded_sm()
                .bg(theme::chart_legend_bg())
                .flex()
                .items_center()
                .flex_wrap()
                .gap_2()
                .text_xs()
                .font_family(theme::mono_font())
                .child(
                    div()
                        .whitespace_nowrap()
                        .text_color(text_muted)
                        .child(format!("{symbol} · {period_label} · {time_disp}")),
                )
                .child(
                    div()
                        .px_1()
                        .rounded_sm()
                        .bg(if sess.is_extended() {
                            ext_bg_color
                        } else {
                            theme::bg_elevated()
                        })
                        .whitespace_nowrap()
                        .text_color(sess_color)
                        .child(sess_lbl),
                )
                .child(
                    div()
                        .whitespace_nowrap()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(text_primary)
                        .child(format!("现:{currency_symbol}{p:.2}")),
                )
                .when(show_vwap, |row| {
                    row.child(
                        div()
                            .whitespace_nowrap()
                            .text_color(vwap_color)
                            .child(format!("均:{currency_symbol}{vw:.2}")),
                    )
                })
                .child(
                    div()
                        .whitespace_nowrap()
                        .text_color(p_color)
                        .child(format!("{p_arrow}{diff:+.2} ({diff_pct:+.2}%)")),
                )
                .child(
                    div()
                        .whitespace_nowrap()
                        .text_color(text_secondary)
                        .child(format!("量:{}", format_compact_vol_local(cf.volume))),
                ),
        )
    });

    let sub_ext_bands: Vec<(f32, f32)> = session_layout
        .extended_bands
        .iter()
        .map(|b| (b.start_slot, b.end_slot))
        .collect();
    let sub_dividers: Vec<(f32, bool)> = session_layout
        .dividers
        .iter()
        .map(|d| {
            (
                d.boundary_slot,
                matches!(
                    d.kind,
                    SessionDividerKind::MiddayBreak | SessionDividerKind::DayBreak
                ),
            )
        })
        .collect();

    let sub_chart_el = render_sub_chart_section(
        SubChartProps {
            bars_f64: Arc::clone(&points_f64),
            slice_range: 0..n,
            indicators,
            is_intraday: true,
            prev_close: base_close,
            active_indicator: sub_indicator,
            hovered_idx,
            left_axis_width: px(INTRADAY_LEFT_AXIS_W),
            right_axis_width: px(INTRADAY_RIGHT_AXIS_W),
            right_offset_bars: 0.0,
            vertical_grid_indices,
            extended_bands: sub_ext_bands,
            session_dividers: sub_dividers,
        },
        on_select_sub_indicator,
    );

    let plot_bounds_canvas = Arc::clone(&plot_bounds_out);
    let plot_bounds_left_axis = Arc::clone(&plot_bounds_out);
    let plot_bounds_right_axis = Arc::clone(&plot_bounds_out);
    let f64_paint = points_f64;
    let vwap_paint = vwap;
    let time_ticks_main = time_ticks.clone();
    let time_ticks_axis = time_ticks;
    let layout_main = session_layout.clone();
    let layout_axis = session_layout;
    let wm_symbol = symbol;
    let wm_period = period_label;

    let main_canvas = canvas(
        move |bounds, _, _| {
            if let Ok(mut guard) = plot_bounds_canvas.lock() {
                *guard = Some(bounds);
            }
            bounds
        },
        move |bounds: Bounds<Pixels>, _, window, cx| {
            let count = f64_paint.len();
            if count == 0 || bounds.size.width <= px(20.0) || bounds.size.height <= px(24.0) {
                return;
            }

            let left = bounds.origin.x;
            let right = bounds.origin.x + bounds.size.width;
            let width = bounds.size.width;
            let pad_y = px(INTRADAY_PAD_Y);
            let price_top = bounds.origin.y + pad_y;
            let price_h = (bounds.size.height - pad_y * 2.0).max(px(20.0));
            let slot_w = time_scale.slot_width(width);
            let x_at = |idx: usize| -> Pixels { time_scale.bar_center_x(idx, left, width) };
            let price_to_y = |p: f64| -> Pixels {
                let ratio = ((top_p - p) / span_p).clamp(0.0, 1.0) as f32;
                price_top + price_h * ratio
            };

            // Layer 1: 特殊盘段底纹 + 微标 + 水印 + 网格与分隔线
            paint_watermark(bounds, &wm_symbol, wm_period, window, cx);
            window.paint_layer(|window| {
                for band in &layout_main.extended_bands {
                    let x0 = left + slot_w * band.start_slot;
                    let x1 = left + slot_w * band.end_slot;
                    if x1 > x0 {
                        window.paint_quad(fill(
                            Bounds {
                                origin: Point {
                                    x: x0,
                                    y: bounds.origin.y,
                                },
                                size: Size {
                                    width: x1 - x0,
                                    height: bounds.size.height,
                                },
                            },
                            ext_bg_color,
                        ));
                        if !is_five_day && !band.label.is_empty() && (x1 - x0) >= px(26.0) {
                            let lbl_size = px(9.5);
                            let mut lbl_color = ext_line_color;
                            lbl_color.a = 0.72;
                            let shaped = measure_canvas_text(
                                band.label,
                                lbl_size,
                                FontWeight::MEDIUM,
                                lbl_color,
                                window,
                            );
                            if shaped.width + px(4.0) <= (x1 - x0) {
                                let tx = x0 + ((x1 - x0) - shaped.width) * 0.5;
                                let ty =
                                    bounds.origin.y + bounds.size.height - lbl_size * 1.4 - px(3.0);
                                paint_shaped_line(
                                    &shaped,
                                    lbl_size,
                                    Point { x: tx, y: ty },
                                    window,
                                    cx,
                                );
                            }
                        }
                    }
                }

                for i in 0..=4 {
                    let y = price_top + price_h * (i as f32 / 4.0);
                    if i == 2 {
                        paint_dashed_h_line(
                            left,
                            right,
                            y,
                            px(5.0),
                            px(4.0),
                            ref_line_color,
                            window,
                        );
                    } else {
                        window.paint_quad(fill(
                            Bounds {
                                origin: Point { x: left, y },
                                size: Size {
                                    width,
                                    height: px(1.0),
                                },
                            },
                            grid_color,
                        ));
                    }
                }

                for t_tick in &time_ticks_main {
                    if t_tick.idx > 0 && t_tick.idx < count {
                        let vx = x_at(t_tick.idx);
                        window.paint_quad(fill(
                            Bounds {
                                origin: Point {
                                    x: vx,
                                    y: price_top,
                                },
                                size: Size {
                                    width: px(1.0),
                                    height: price_h,
                                },
                            },
                            v_grid_color,
                        ));
                    }
                }

                for div_item in &layout_main.dividers {
                    let bx = left + slot_w * div_item.boundary_slot;
                    let (col, dash, gap) = match div_item.kind {
                        SessionDividerKind::MiddayBreak => {
                            (session_divider_color, px(5.0), px(3.0))
                        }
                        SessionDividerKind::DayBreak => (day_divider_color, px(4.0), px(3.0)),
                        SessionDividerKind::SessionBoundary => {
                            (boundary_divider_color, px(3.0), px(3.0))
                        }
                    };
                    paint_dashed_v_line(
                        bx,
                        bounds.origin.y,
                        bounds.origin.y + bounds.size.height,
                        dash,
                        gap,
                        col,
                        window,
                    );
                }

                if let Some(idx) = hovered_idx
                    && idx < count
                {
                    let cx_px = x_at(idx);
                    let slot_left = cx_px - slot_w * 0.5;
                    window.paint_quad(fill(
                        Bounds {
                            origin: Point {
                                x: slot_left,
                                y: price_top,
                            },
                            size: Size {
                                width: slot_w.max(px(3.0)),
                                height: price_h,
                            },
                        },
                        hover_band_color,
                    ));
                }
            });

            // Layer 2: 渐变面积阴影 + VWAP + 分段折线
            if count >= 2 {
                let baseline_y = price_top + price_h;
                let mut area = PathBuilder::fill();
                area.move_to(Point {
                    x: x_at(0),
                    y: baseline_y,
                });
                for (i, c) in f64_paint.iter().enumerate() {
                    area.line_to(Point {
                        x: x_at(i),
                        y: price_to_y(c.close),
                    });
                }
                area.line_to(Point {
                    x: x_at(count - 1),
                    y: baseline_y,
                });
                area.close();
                if let Ok(path) = area.build() {
                    window.paint_path(
                        path,
                        linear_gradient(
                            180.0,
                            linear_color_stop(area_top_color, 0.0),
                            linear_color_stop(area_bot_color, 1.0),
                        ),
                    );
                }

                if show_vwap {
                    let mut vwap_path = PathBuilder::stroke(px(1.3));
                    for (i, c) in f64_paint.iter().enumerate() {
                        let px_x = x_at(i);
                        let vw = vwap_paint.get(i).copied().unwrap_or(c.close);
                        let py_vw = price_to_y(vw);
                        if i == 0 {
                            vwap_path.move_to(Point { x: px_x, y: py_vw });
                        } else {
                            vwap_path.line_to(Point { x: px_x, y: py_vw });
                        }
                    }
                    if let Ok(path) = vwap_path.build() {
                        window.paint_path(path, vwap_color);
                    }
                }

                let mut seg_start = 0usize;
                while seg_start + 1 < count {
                    let seg_ext = layout_main
                        .point_sessions
                        .get(seg_start)
                        .copied()
                        .unwrap_or(TradingSessionKind::Regular)
                        .is_extended()
                        || layout_main
                            .point_sessions
                            .get(seg_start + 1)
                            .copied()
                            .unwrap_or(TradingSessionKind::Regular)
                            .is_extended();
                    let mut seg_end = seg_start + 1;
                    while seg_end + 1 < count {
                        let next_ext = layout_main
                            .point_sessions
                            .get(seg_end)
                            .copied()
                            .unwrap_or(TradingSessionKind::Regular)
                            .is_extended()
                            || layout_main
                                .point_sessions
                                .get(seg_end + 1)
                                .copied()
                                .unwrap_or(TradingSessionKind::Regular)
                                .is_extended();
                        if next_ext != seg_ext {
                            break;
                        }
                        seg_end += 1;
                    }
                    let mut seg_path = PathBuilder::stroke(px(if seg_ext { 1.4 } else { 1.6 }));
                    for (offset, c) in f64_paint[seg_start..=seg_end].iter().enumerate() {
                        let i = seg_start + offset;
                        let pt = Point {
                            x: x_at(i),
                            y: price_to_y(c.close),
                        };
                        if offset == 0 {
                            seg_path.move_to(pt);
                        } else {
                            seg_path.line_to(pt);
                        }
                    }
                    if let Ok(path) = seg_path.build() {
                        window.paint_path(path, if seg_ext { ext_line_color } else { line_color });
                    }
                    seg_start = seg_end;
                }
            }

            // Layer 3: 最新价虚线、圆点与十字光标
            window.paint_layer(|window| {
                let last_x = x_at(count - 1);
                let last_y = price_to_y(latest_close);
                let mut dash_col = trend_accent;
                dash_col.a = 0.6;
                paint_dashed_h_line(left, right, last_y, px(4.0), px(4.0), dash_col, window);
                paint_circle_dot(
                    Point {
                        x: last_x,
                        y: last_y,
                    },
                    px(3.5),
                    trend_accent,
                    Some(latest_halo_color),
                    window,
                );

                if let Some(idx) = hovered_idx
                    && idx < count
                {
                    let cx_px = x_at(idx);
                    paint_dashed_v_line(
                        cx_px,
                        bounds.origin.y,
                        bounds.origin.y + bounds.size.height,
                        px(4.0),
                        px(4.0),
                        crosshair_color,
                        window,
                    );
                    let close_y = price_to_y(f64_paint[idx].close);
                    let hy = hover_pos
                        .map(|hp| hp.y)
                        .filter(|y| *y >= price_top && *y <= price_top + price_h)
                        .unwrap_or(close_y);
                    paint_dashed_h_line(left, right, hy, px(4.0), px(4.0), crosshair_color, window);
                    paint_circle_dot(
                        Point {
                            x: cx_px,
                            y: close_y,
                        },
                        px(3.5),
                        focus_dot_color,
                        Some(focus_halo_color),
                        window,
                    );
                }
            });
        },
    )
    .size_full();

    // 左侧价格轴 Canvas
    let left_axis_canvas = canvas(
        move |bounds, _, _| bounds,
        move |bounds: Bounds<Pixels>, _, window, cx| {
            let pad_y = px(INTRADAY_PAD_Y);
            let price_top = bounds.origin.y + pad_y;
            let price_h = (bounds.size.height - pad_y * 2.0).max(px(20.0));
            let font_size = px(10.0);
            let line_h = font_size * 1.25;

            window.paint_layer(|window| {
                for i in 0..=4 {
                    let frac = i as f32 / 4.0;
                    let y = price_top + price_h * frac;
                    let p = top_p - span_p * (frac as f64);
                    let color = if i < 2 {
                        gain_color
                    } else if i == 2 {
                        text_secondary
                    } else {
                        loss_color
                    };
                    let label = format!("{currency_symbol}{p:.2}");
                    window.paint_quad(fill(
                        Bounds {
                            origin: Point {
                                x: bounds.origin.x + bounds.size.width - px(4.0),
                                y,
                            },
                            size: Size {
                                width: px(4.0),
                                height: px(1.0),
                            },
                        },
                        border_subtle,
                    ));
                    let shaped =
                        measure_canvas_text(&label, font_size, FontWeight::NORMAL, color, window);
                    let tx = (bounds.origin.x + bounds.size.width - shaped.width - px(6.0))
                        .max(bounds.origin.x + px(3.0));
                    let ty = (y - line_h * 0.5).clamp(
                        bounds.origin.y + px(1.0),
                        bounds.origin.y + bounds.size.height - line_h - px(1.0),
                    );
                    paint_shaped_line(&shaped, font_size, Point { x: tx, y: ty }, window, cx);
                }

                let pill_h = px(17.0);
                if n > 0 {
                    let y_last = price_top
                        + price_h * (((top_p - latest_close) / span_p).clamp(0.0, 1.0) as f32);
                    let pill_top = (y_last - pill_h * 0.5).clamp(
                        bounds.origin.y + px(1.0),
                        bounds.origin.y + bounds.size.height - pill_h - px(1.0),
                    );
                    paint_axis_pill(
                        Bounds {
                            origin: Point {
                                x: bounds.origin.x + px(2.0),
                                y: pill_top,
                            },
                            size: Size {
                                width: (bounds.size.width - px(4.0)).max(px(24.0)),
                                height: pill_h,
                            },
                        },
                        &format!("{currency_symbol}{latest_close:.2}"),
                        font_size,
                        FontWeight::BOLD,
                        if latest_is_gain {
                            gain_fill_bg
                        } else {
                            loss_fill_bg
                        },
                        if latest_is_gain {
                            gain_fill_fg
                        } else {
                            loss_fill_fg
                        },
                        None,
                        true,
                        window,
                        cx,
                    );
                }

                if hovered_idx.is_some()
                    && let Some(hp) = hover_pos
                    && let Some(pb) = plot_bounds_left_axis.lock().ok().and_then(|g| *g)
                    && pb.size.height > px(20.0)
                {
                    let p_top = pb.origin.y + pad_y;
                    let p_h = (pb.size.height - pad_y * 2.0).max(px(20.0));
                    let frac = ((hp.y - p_top) / p_h).clamp(0.0, 1.0);
                    let price_at_y = top_p - span_p * (frac as f64);
                    let y_hover = price_top + price_h * frac;
                    let pill_top = (y_hover - pill_h * 0.5).clamp(
                        bounds.origin.y + px(1.0),
                        bounds.origin.y + bounds.size.height - pill_h - px(1.0),
                    );
                    paint_axis_pill(
                        Bounds {
                            origin: Point {
                                x: bounds.origin.x + px(2.0),
                                y: pill_top,
                            },
                            size: Size {
                                width: (bounds.size.width - px(4.0)).max(px(24.0)),
                                height: pill_h,
                            },
                        },
                        &format!("{currency_symbol}{price_at_y:.2}"),
                        font_size,
                        FontWeight::MEDIUM,
                        bg_elevated,
                        text_primary,
                        Some(border_focus),
                        true,
                        window,
                        cx,
                    );
                }
            });
        },
    )
    .size_full();

    // 右侧涨跌幅轴 Canvas
    let right_axis_canvas = canvas(
        move |bounds, _, _| bounds,
        move |bounds: Bounds<Pixels>, _, window, cx| {
            let pad_y = px(INTRADAY_PAD_Y);
            let price_top = bounds.origin.y + pad_y;
            let price_h = (bounds.size.height - pad_y * 2.0).max(px(20.0));
            let font_size = px(10.0);
            let line_h = font_size * 1.25;

            window.paint_layer(|window| {
                for i in 0..=4 {
                    let frac = i as f32 / 4.0;
                    let y = price_top + price_h * frac;
                    let pct = max_pct_dev * (1.0 - 2.0 * (frac as f64));
                    let color = if i < 2 {
                        gain_color
                    } else if i == 2 {
                        text_secondary
                    } else {
                        loss_color
                    };
                    let label = if i == 2 {
                        "0.00%".to_string()
                    } else {
                        format!("{pct:+.2}%")
                    };
                    window.paint_quad(fill(
                        Bounds {
                            origin: Point {
                                x: bounds.origin.x,
                                y,
                            },
                            size: Size {
                                width: px(4.0),
                                height: px(1.0),
                            },
                        },
                        border_subtle,
                    ));
                    let shaped =
                        measure_canvas_text(&label, font_size, FontWeight::NORMAL, color, window);
                    let tx = (bounds.origin.x + bounds.size.width - shaped.width - px(6.0))
                        .max(bounds.origin.x + px(5.0));
                    let ty = (y - line_h * 0.5).clamp(
                        bounds.origin.y + px(1.0),
                        bounds.origin.y + bounds.size.height - line_h - px(1.0),
                    );
                    paint_shaped_line(&shaped, font_size, Point { x: tx, y: ty }, window, cx);
                }

                let pill_h = px(17.0);
                if n > 0 {
                    let y_last = price_top
                        + price_h * (((top_p - latest_close) / span_p).clamp(0.0, 1.0) as f32);
                    let pill_top = (y_last - pill_h * 0.5).clamp(
                        bounds.origin.y + px(1.0),
                        bounds.origin.y + bounds.size.height - pill_h - px(1.0),
                    );
                    paint_axis_pill(
                        Bounds {
                            origin: Point {
                                x: bounds.origin.x + px(2.0),
                                y: pill_top,
                            },
                            size: Size {
                                width: (bounds.size.width - px(4.0)).max(px(24.0)),
                                height: pill_h,
                            },
                        },
                        &format!("{latest_pct:+.2}%"),
                        font_size,
                        FontWeight::BOLD,
                        if latest_is_gain {
                            gain_fill_bg
                        } else {
                            loss_fill_bg
                        },
                        if latest_is_gain {
                            gain_fill_fg
                        } else {
                            loss_fill_fg
                        },
                        None,
                        true,
                        window,
                        cx,
                    );
                }

                if hovered_idx.is_some()
                    && let Some(hp) = hover_pos
                    && let Some(pb) = plot_bounds_right_axis.lock().ok().and_then(|g| *g)
                    && pb.size.height > px(20.0)
                {
                    let p_top = pb.origin.y + pad_y;
                    let p_h = (pb.size.height - pad_y * 2.0).max(px(20.0));
                    let frac = ((hp.y - p_top) / p_h).clamp(0.0, 1.0);
                    let price_at_y = top_p - span_p * (frac as f64);
                    let pct_at_y = if base_close > 0.0 {
                        (price_at_y - base_close) / base_close * 100.0
                    } else {
                        0.0
                    };
                    let y_hover = price_top + price_h * frac;
                    let pill_top = (y_hover - pill_h * 0.5).clamp(
                        bounds.origin.y + px(1.0),
                        bounds.origin.y + bounds.size.height - pill_h - px(1.0),
                    );
                    paint_axis_pill(
                        Bounds {
                            origin: Point {
                                x: bounds.origin.x + px(2.0),
                                y: pill_top,
                            },
                            size: Size {
                                width: (bounds.size.width - px(4.0)).max(px(24.0)),
                                height: pill_h,
                            },
                        },
                        &format!("{pct_at_y:+.2}%"),
                        font_size,
                        FontWeight::MEDIUM,
                        bg_elevated,
                        text_primary,
                        Some(border_focus),
                        true,
                        window,
                        cx,
                    );
                }
            });
        },
    )
    .size_full();

    // 底部时间轴 Canvas
    let time_axis_canvas = canvas(
        move |bounds, _, _| bounds,
        move |bounds: Bounds<Pixels>, _, window, cx| {
            let left = bounds.origin.x;
            let right = bounds.origin.x + bounds.size.width;
            let width = bounds.size.width;
            let top = bounds.origin.y;
            let slot_w = time_scale.slot_width(width);
            let font_size = px(10.0);
            let line_h = font_size * 1.25;

            window.paint_layer(|window| {
                let mut occupied: Vec<(Pixels, Pixels)> = Vec::new();
                let mut try_draw_tick =
                    |cx_px: Pixels,
                     label: &str,
                     is_major: bool,
                     window: &mut gpui_kit::Window,
                     cx: &mut gpui_kit::App| {
                        let weight = if is_major {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::NORMAL
                        };
                        let color = if is_major { text_primary } else { text_muted };
                        let shaped = measure_canvas_text(label, font_size, weight, color, window);
                        let text_x = (cx_px - shaped.width * 0.5).clamp(
                            left + px(2.0),
                            (right - shaped.width - px(2.0)).max(left + px(2.0)),
                        );
                        let text_r = text_x + shaped.width;
                        if occupied
                            .iter()
                            .any(|&(l, r)| text_x < r + px(10.0) && text_r + px(10.0) > l)
                        {
                            return;
                        }
                        window.paint_quad(fill(
                            Bounds {
                                origin: Point { x: cx_px, y: top },
                                size: Size {
                                    width: px(1.0),
                                    height: px(4.0),
                                },
                            },
                            if is_major {
                                session_divider_color
                            } else {
                                border_subtle
                            },
                        ));
                        paint_shaped_line(
                            &shaped,
                            font_size,
                            Point {
                                x: text_x,
                                y: top + px(6.0),
                            },
                            window,
                            cx,
                        );
                        occupied.push((text_x, text_r));
                    };

                for div_item in &layout_axis.dividers {
                    if let Some(lbl) = div_item.axis_label {
                        let bx = left + slot_w * div_item.boundary_slot;
                        try_draw_tick(bx, lbl, true, window, cx);
                    }
                }

                for t_tick in &time_ticks_axis {
                    if t_tick.idx >= n {
                        continue;
                    }
                    let cx_px = time_scale.bar_center_x(t_tick.idx, left, width);
                    try_draw_tick(cx_px, &t_tick.label, t_tick.is_major, window, cx);
                }

                if let Some(idx) = hovered_idx
                    && idx < n
                    && let Some(lbl) = &hover_time_label
                {
                    let cx_px = time_scale.bar_center_x(idx, left, width);
                    let shaped = measure_canvas_text(
                        lbl,
                        font_size,
                        FontWeight::SEMIBOLD,
                        accent_text,
                        window,
                    );
                    let pill_w = shaped.width + px(12.0);
                    let pill_h = (line_h + px(4.0)).min(bounds.size.height - px(4.0));
                    let pill_x = (cx_px - pill_w * 0.5).clamp(
                        left + px(2.0),
                        (right - pill_w - px(2.0)).max(left + px(2.0)),
                    );
                    let pill_y = top + (bounds.size.height - pill_h) * 0.5;
                    paint_axis_pill(
                        Bounds {
                            origin: Point {
                                x: pill_x,
                                y: pill_y,
                            },
                            size: Size {
                                width: pill_w,
                                height: pill_h,
                            },
                        },
                        lbl,
                        font_size,
                        FontWeight::SEMIBOLD,
                        accent_bg,
                        accent_text,
                        Some(border_focus),
                        false,
                        window,
                        cx,
                    );
                }
            });
        },
    )
    .size_full();

    div()
        .size_full()
        .flex()
        .flex_col()
        .bg(theme::bg_root())
        .overflow_hidden()
        .cursor_crosshair()
        .child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_row()
                .child(
                    div()
                        .w(px(INTRADAY_LEFT_AXIS_W))
                        .h_full()
                        .bg(theme::bg_sidebar())
                        .border_r_1()
                        .border_color(theme::border_subtle())
                        .child(left_axis_canvas),
                )
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .child(main_canvas)
                        .when_some(legend_overlay, |el, ov| el.child(ov)),
                )
                .child(
                    div()
                        .w(px(INTRADAY_RIGHT_AXIS_W))
                        .h_full()
                        .bg(theme::bg_sidebar())
                        .border_l_1()
                        .border_color(theme::border_subtle())
                        .child(right_axis_canvas),
                ),
        )
        .child(sub_chart_el)
        .child(
            div()
                .h(px(24.0))
                .w_full()
                .bg(theme::bg_sidebar())
                .border_t_1()
                .border_color(theme::border_subtle())
                .flex()
                .flex_row()
                .child(
                    div()
                        .w(px(INTRADAY_LEFT_AXIS_W))
                        .h_full()
                        .border_r_1()
                        .border_color(theme::border_subtle()),
                )
                .child(div().flex_1().min_w_0().h_full().child(time_axis_canvas))
                .child(
                    div()
                        .w(px(INTRADAY_RIGHT_AXIS_W))
                        .h_full()
                        .border_l_1()
                        .border_color(theme::border_subtle()),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use folio_finance::synthesize_intraday_for_market;
    use rust_decimal::Decimal;

    fn mk_daily(day: &str) -> Candle {
        let p = Decimal::from(40);
        Candle {
            date: day.to_string(),
            open: p,
            high: p + Decimal::ONE,
            low: p - Decimal::ONE,
            close: p,
            volume: 100_000,
            change: None,
            change_percent: None,
        }
    }

    #[test]
    fn cn_intraday_detects_midday_break_and_auction_bands() {
        let daily = vec![mk_daily("2026-12-18"), mk_daily("2026-12-19")];
        let pts = synthesize_intraday_for_market(&daily, None, 1, MarketRegion::Cn);
        let layout = analyze_intraday_sessions(&pts, MarketRegion::Cn, false);

        assert!(
            layout
                .dividers
                .iter()
                .any(|d| d.kind == SessionDividerKind::MiddayBreak
                    && d.axis_label == Some("11:30/13:00"))
        );
        assert_eq!(layout.extended_bands.len(), 2);
        assert_eq!(layout.extended_bands[0].label, "竞价");
        assert_eq!(layout.extended_bands[1].label, "尾竞");
    }

    #[test]
    fn hk_and_us_intraday_classify_sessions_correctly() {
        let daily = vec![mk_daily("2026-12-18"), mk_daily("2026-12-19")];

        let hk_pts = synthesize_intraday_for_market(&daily, None, 2, MarketRegion::Hk);
        let hk_layout = analyze_intraday_sessions(&hk_pts, MarketRegion::Hk, true);
        assert!(
            hk_layout
                .dividers
                .iter()
                .any(|d| d.kind == SessionDividerKind::DayBreak)
        );
        assert!(
            hk_layout
                .dividers
                .iter()
                .any(|d| d.kind == SessionDividerKind::MiddayBreak
                    && d.axis_label == Some("12:00/13:00"))
        );

        let us_pts = synthesize_intraday_for_market(&daily, None, 1, MarketRegion::Us);
        let us_layout = analyze_intraday_sessions(&us_pts, MarketRegion::Us, false);
        assert!(
            !us_layout
                .dividers
                .iter()
                .any(|d| d.kind == SessionDividerKind::MiddayBreak)
        );
        assert_eq!(us_layout.extended_bands.len(), 2);
        assert_eq!(us_layout.extended_bands[0].label, "盘前");
        assert_eq!(us_layout.extended_bands[1].label, "盘后");
    }
}
