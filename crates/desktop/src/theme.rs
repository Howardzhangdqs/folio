use std::borrow::Cow;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use folio_finance::MarketRegion;
use gpui_kit::assets::{AllAssets, IconName};
use gpui_kit::component::animation::{EffectTransition, ease_out_cubic};
use gpui_kit::component::highlighter::HighlightTheme;
use gpui_kit::component::text::{
    MarkdownExtensions, MarkdownNode, MarkdownParseContext, MarkdownPlugin, TextView,
    TextViewStyle, markdown_ast,
};
use gpui_kit::component::{Theme, ThemeMode, ThemeTokens};
use gpui_kit::{
    App, AssetSource, ElementId, Hsla, IntoElement, Overflow, ParentElement, Result,
    SharedString, StyleRefinement, Styled, Window, div, px, rems, rgb, svg,
};

pub const SCROLLBAR_GUTTER_PX: f32 = 16.0;
pub const EMPTY_VALUE: &str = "-";

/// 圆角语义常量（单位：px），遵循同心圆角公式 `R_inner = max(0, R_outer - inset)`。
///
/// 注意：GPUI `ContentMask` 仅保存矩形 `Bounds<Pixels>`，因此 `overflow_hidden()` **不会**按圆角蒙版裁切子元素。
/// 在圆角容器内放置列表子项时：
/// - 推荐方式：容器使用内边距 + `gap_*()`，子项自身使用同心圆角（如外层 `rounded_xl()` 12px、内行 `rounded_lg()` 8px）；
/// - 贴边分组方式：仅对首项施加顶部圆角、尾项施加底部圆角（可复用 [`apply_grouped_row_radius`]），
///   禁止内层选中框的直角 `border_1()` 或满幅不透明背景刺穿外层圆角。
/// - `rounded_full()` 仅限单行胶囊、徽章、头像、圆点与极短开关，多行卡片与宽列表行禁止使用。
pub const RADIUS_CARD_PX: f32 = 12.0; // rounded_xl(): 卡片、浮层、设置区块容器
pub const RADIUS_ROW_PX: f32 = 8.0; // rounded_lg(): 卡片内部列表行、会话行、导航行
pub const RADIUS_CONTROL_PX: f32 = 8.0; // rounded_lg(): 按钮、输入框、分段控件
pub const RADIUS_CHIP_PX: f32 = 6.0; // rounded_md(): 小徽标、标签芯片、键盘快捷键提示

/// 统一动效时长常量（单位：ms，全部使用 `ease_out_cubic` 单次过渡，硬上限 `300ms`）。
///
/// 所有过渡函数均通过 `EffectTransition::apply` -> `AnimationExt::with_animation` 实现，
/// GPUI 在 `App::reduce_motion()` 为 `true` 时（已由 `gpui_kit::init` -> `gpui_base::reduce_motion::init`
/// 自动同步 macOS / Windows / Linux XDG Portal 系统偏好）会自动跳过插值并直接渲染终态，零额外动画帧。
pub const MOTION_DURATION_POPOVER_MS: u64 = 120;
pub const MOTION_DURATION_TAB_MS: u64 = 140;
pub const MOTION_DURATION_SECTION_MS: u64 = 150;
pub const MOTION_DURATION_STAGE_MS: u64 = 160;
pub const MOTION_DURATION_DRAWER_MS: u64 = 160;
pub const MOTION_DURATION_MODE_MS: u64 = 180;
pub const MOTION_DURATION_SIDEBAR_OPEN_MS: u64 = 200;
pub const MOTION_DURATION_SIDEBAR_CLOSE_MS: u64 = 180;
pub const MOTION_DURATION_MAX_MS: u64 = 300;

/// 按同心圆角规则计算内层圆角半径（px）：`max(0.0, outer_radius_px - inset_px)`。
pub fn concentric_inner_radius_px(outer_radius_px: f32, inset_px: f32) -> f32 {
    (outer_radius_px - inset_px).max(0.0)
}

/// 为贴边圆角分组列表中的行显式匹配首/尾圆角，避免直角背景或 `border_1()` 刺穿外层圆角容器。
///
/// - 仅首项（`is_first && !is_last`）：设置 `rounded_tl` / `rounded_tr`；
/// - 仅尾项（`!is_first && is_last`）：设置 `rounded_bl` / `rounded_br`；
/// - 唯一项（`is_first && is_last`）：设置四角圆角；
/// - 中间项：保持直角，由外层容器与行间分割线衔接。
pub fn apply_grouped_row_radius<E: Styled>(
    el: E,
    is_first: bool,
    is_last: bool,
    radius_px: f32,
) -> E {
    let r = px(radius_px.max(0.0));
    match (is_first, is_last) {
        (true, true) => el.rounded(r),
        (true, false) => el.rounded_tl(r).rounded_tr(r),
        (false, true) => el.rounded_bl(r).rounded_br(r),
        (false, false) => el,
    }
}

const PANEL_LEFT_FILLED_PATH: &str = "icons/folio/panel-left-filled.svg";
const PANEL_RIGHT_FILLED_PATH: &str = "icons/folio/panel-right-filled.svg";

const PANEL_LEFT_FILLED_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M5 3h4v18H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2Z" fill="currentColor" stroke="none"/><rect width="18" height="18" x="3" y="3" rx="2"/></svg>"#;
const PANEL_RIGHT_FILLED_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M15 3h4a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2h-4V3Z" fill="currentColor" stroke="none"/><rect width="18" height="18" x="3" y="3" rx="2"/></svg>"#;

/// 在 `gpui_kit::assets::AllAssets` 基础上叠加 Folio 自定义实心侧边栏 SVG 资产。
#[derive(Clone, Copy, Debug, Default)]
pub struct FolioAssets;

impl AssetSource for FolioAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match path {
            PANEL_LEFT_FILLED_PATH => Ok(Some(Cow::Borrowed(PANEL_LEFT_FILLED_SVG))),
            PANEL_RIGHT_FILLED_PATH => Ok(Some(Cow::Borrowed(PANEL_RIGHT_FILLED_SVG))),
            _ => AllAssets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut items = AllAssets.list(path)?;
        for extra in [PANEL_LEFT_FILLED_PATH, PANEL_RIGHT_FILLED_PATH] {
            if extra.starts_with(path) && !items.iter().any(|existing| existing.as_ref() == extra) {
                items.push(SharedString::from(extra));
            }
        }
        Ok(items)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct AccentPalette {
    pub primary: u32,
    pub hover: u32,
    pub active: u32,
    pub text: u32,
    pub on_fill: u32,
    pub border_focus: u32,
}

#[derive(Debug, Clone, Copy)]
pub struct BasePalette {
    pub bg_root: u32,
    pub bg_sidebar: u32,
    pub bg_surface: u32,
    pub bg_elevated: u32,
    pub bg_active_tab: u32,
    pub bg_hover: u32,
    pub border_subtle: u32,
    pub border_strong: u32,
    pub text_primary: u32,
    pub text_secondary: u32,
    pub text_muted: u32,
    pub button_surface: u32,
    pub button_surface_hover: u32,
    pub button_surface_active: u32,
    pub green_text: u32,
    pub red_text: u32,
    pub green_fill: u32,
    pub green_on_fill: u32,
    pub red_fill: u32,
    pub red_on_fill: u32,
    pub ma_sma5: u32,
    pub ma_sma10: u32,
    pub ma_sma20: u32,
    pub aux_series: [u32; 4],
}

pub const DARK_BASE: BasePalette = BasePalette {
    bg_root: 0x000000,
    bg_sidebar: 0x070708,
    bg_surface: 0x0D0D0F,
    bg_elevated: 0x151518,
    bg_active_tab: 0x1B1B1F,
    bg_hover: 0x222227,
    border_subtle: 0x202026,
    border_strong: 0x484852,
    text_primary: 0xFFFFFF,
    text_secondary: 0xC8C8CE,
    text_muted: 0x9898A0,
    button_surface: 0x1D1D22,
    button_surface_hover: 0x28282F,
    button_surface_active: 0x32323B,
    green_text: 0x10E38E,
    red_text: 0xFF6B7A,
    green_fill: 0x00C875,
    green_on_fill: 0x000000,
    red_fill: 0xD91E3A,
    red_on_fill: 0xFFFFFF,
    ma_sma5: 0xF5A623,
    ma_sma10: 0xC084FC,
    ma_sma20: 0x4DA6FF,
    aux_series: [0xFFFFFF, 0x4DA6FF, 0x10E38E, 0xF5A623],
};

pub const LIGHT_BASE: BasePalette = BasePalette {
    bg_root: 0xF7F7F5,
    bg_sidebar: 0xEFEFED,
    bg_surface: 0xFFFFFF,
    bg_elevated: 0xF2F2EF,
    bg_active_tab: 0xE6E6E2,
    bg_hover: 0xDFDFDA,
    border_subtle: 0xD4D4D8,
    border_strong: 0x71717A,
    text_primary: 0x0F0F12,
    text_secondary: 0x3F3F46,
    text_muted: 0x52525B,
    button_surface: 0xE8E8E4,
    button_surface_hover: 0xDCDCD6,
    button_surface_active: 0xD0D0C8,
    green_text: 0x0B5D37,
    red_text: 0xA30F33,
    green_fill: 0x0E6B40,
    green_on_fill: 0xFFFFFF,
    red_fill: 0xBE123C,
    red_on_fill: 0xFFFFFF,
    ma_sma5: 0xB45309,
    ma_sma10: 0x7E22CE,
    ma_sma20: 0x1D5FA8,
    aux_series: [0x0F0F12, 0x1D5FA8, 0x0E6B40, 0xB45309],
};

pub const DARK_EMERALD_ACCENT: AccentPalette = AccentPalette {
    primary: 0x00C875,
    hover: 0x10E38E,
    active: 0x00A862,
    text: 0x10E38E,
    on_fill: 0x000000,
    border_focus: 0x00C875,
};

pub const DARK_CRIMSON_ACCENT: AccentPalette = AccentPalette {
    primary: 0xD91E3A,
    hover: 0xEC2B47,
    active: 0xB8162F,
    text: 0xFF6B81,
    on_fill: 0xFFFFFF,
    border_focus: 0xE62E4D,
};

pub const LIGHT_EMERALD_ACCENT: AccentPalette = AccentPalette {
    primary: 0x0E6B40,
    hover: 0x117E4C,
    active: 0x0B5734,
    text: 0x0B5D37,
    on_fill: 0xFFFFFF,
    border_focus: 0x0E6B40,
};

pub const LIGHT_CRIMSON_ACCENT: AccentPalette = AccentPalette {
    primary: 0xBE123C,
    hover: 0xD11945,
    active: 0x9F1239,
    text: 0xA30F33,
    on_fill: 0xFFFFFF,
    border_focus: 0xBE123C,
};

pub const DARK_SINOLINK_ACCENT: AccentPalette = AccentPalette {
    primary: 0x0073BC,
    hover: 0x007BC7,
    active: 0x005C99,
    text: 0x36C2FF,
    on_fill: 0xFFFFFF,
    border_focus: 0x00AEEF,
};

pub const LIGHT_SINOLINK_ACCENT: AccentPalette = AccentPalette {
    primary: 0x0073BC,
    hover: 0x0062A3,
    active: 0x005187,
    text: 0x005087,
    on_fill: 0xFFFFFF,
    border_focus: 0x0073BC,
};

static IS_DARK_MODE: AtomicBool = AtomicBool::new(true);
static IS_RED_UP: AtomicBool = AtomicBool::new(false);
static IS_AGENT_VIEW_ACCENT: AtomicBool = AtomicBool::new(false);
static MONO_FONT: OnceLock<SharedString> = OnceLock::new();

pub fn is_dark() -> bool {
    IS_DARK_MODE.load(Ordering::Relaxed)
}

pub fn is_red_up() -> bool {
    IS_RED_UP.load(Ordering::Relaxed)
}

pub fn is_agent_view_accent() -> bool {
    IS_AGENT_VIEW_ACCENT.load(Ordering::Relaxed)
}

pub fn active_base() -> &'static BasePalette {
    if is_dark() { &DARK_BASE } else { &LIGHT_BASE }
}

pub fn active_accent() -> &'static AccentPalette {
    if is_agent_view_accent() {
        return if is_dark() {
            &DARK_SINOLINK_ACCENT
        } else {
            &LIGHT_SINOLINK_ACCENT
        };
    }
    match (is_dark(), is_red_up()) {
        (true, false) => &DARK_EMERALD_ACCENT,
        (true, true) => &DARK_CRIMSON_ACCENT,
        (false, false) => &LIGHT_EMERALD_ACCENT,
        (false, true) => &LIGHT_CRIMSON_ACCENT,
    }
}

/// 返回启动阶段探测到的安全等宽字体族名（禁止硬编码未安装字体族以免 GPUI 布局 panic）。
pub fn mono_font() -> SharedString {
    MONO_FONT
        .get()
        .cloned()
        .unwrap_or_else(|| SharedString::from(".SystemUIFont"))
}

fn hsla_with_alpha(hex: u32, alpha: f32) -> Hsla {
    let mut color: Hsla = rgb(hex).into();
    color.a = alpha;
    color
}

pub fn bg_root() -> Hsla {
    rgb(active_base().bg_root).into()
}

pub fn bg_sidebar() -> Hsla {
    rgb(active_base().bg_sidebar).into()
}

pub fn bg_surface() -> Hsla {
    rgb(active_base().bg_surface).into()
}

pub fn bg_elevated() -> Hsla {
    rgb(active_base().bg_elevated).into()
}

pub fn bg_hover() -> Hsla {
    rgb(active_base().bg_hover).into()
}

pub fn bg_active_tab() -> Hsla {
    rgb(active_base().bg_active_tab).into()
}

pub fn border_subtle() -> Hsla {
    rgb(active_base().border_subtle).into()
}

pub fn border_strong() -> Hsla {
    rgb(active_base().border_strong).into()
}

pub fn border_focus() -> Hsla {
    rgb(active_accent().border_focus).into()
}

pub fn text_primary() -> Hsla {
    rgb(active_base().text_primary).into()
}

pub fn text_secondary() -> Hsla {
    rgb(active_base().text_secondary).into()
}

pub fn text_muted() -> Hsla {
    rgb(active_base().text_muted).into()
}

pub fn accent_primary() -> Hsla {
    rgb(active_accent().primary).into()
}

pub fn accent_hover() -> Hsla {
    rgb(active_accent().hover).into()
}

pub fn accent_active() -> Hsla {
    rgb(active_accent().active).into()
}

pub fn accent_text() -> Hsla {
    rgb(active_accent().text).into()
}

pub fn accent_on_fill() -> Hsla {
    rgb(active_accent().on_fill).into()
}

pub fn accent_bg() -> Hsla {
    hsla_with_alpha(active_accent().primary, 0.16)
}

pub fn button_surface() -> Hsla {
    rgb(active_base().button_surface).into()
}

pub fn button_surface_hover() -> Hsla {
    rgb(active_base().button_surface_hover).into()
}

pub fn button_surface_active() -> Hsla {
    rgb(active_base().button_surface_active).into()
}

pub fn ma_sma5() -> Hsla {
    rgb(active_base().ma_sma5).into()
}

pub fn ma_sma10() -> Hsla {
    rgb(active_base().ma_sma10).into()
}

pub fn ma_sma20() -> Hsla {
    rgb(active_base().ma_sma20).into()
}

pub fn ma_sma50() -> Hsla {
    text_muted()
}

pub fn boll_band_fill() -> Hsla {
    if is_dark() {
        hsla_with_alpha(active_base().ma_sma20, 0.07)
    } else {
        hsla_with_alpha(active_base().ma_sma20, 0.08)
    }
}

/// 系统级成功状态色（恒为翡翠绿，不随 A股/港股 红涨规则反转）。
pub fn status_ok() -> Hsla {
    rgb(active_base().green_text).into()
}

/// 系统级错误/异常状态色（恒为朱红，不随 A股/港股 红涨规则反转）。
pub fn status_err() -> Hsla {
    rgb(active_base().red_text).into()
}

/// 按指定市场区域返回「上涨」文字色（美股绿 / A股与港股红）。
pub fn market_gain_color(region: MarketRegion) -> Hsla {
    let base = active_base();
    rgb(if region.is_red_up() {
        base.red_text
    } else {
        base.green_text
    })
    .into()
}

/// 按指定市场区域返回「下跌」文字色（美股红 / A股与港股绿）。
pub fn market_loss_color(region: MarketRegion) -> Hsla {
    let base = active_base();
    rgb(if region.is_red_up() {
        base.green_text
    } else {
        base.red_text
    })
    .into()
}

/// 当前活跃市场的「上涨」文字色。
pub fn gain_color() -> Hsla {
    let base = active_base();
    rgb(if is_red_up() {
        base.red_text
    } else {
        base.green_text
    })
    .into()
}

/// 当前活跃市场的「下跌」文字色。
pub fn loss_color() -> Hsla {
    let base = active_base();
    rgb(if is_red_up() {
        base.green_text
    } else {
        base.red_text
    })
    .into()
}

pub fn gain_bg() -> Hsla {
    let base = active_base();
    hsla_with_alpha(
        if is_red_up() {
            base.red_text
        } else {
            base.green_text
        },
        0.14,
    )
}

pub fn loss_bg() -> Hsla {
    let base = active_base();
    hsla_with_alpha(
        if is_red_up() {
            base.green_text
        } else {
            base.red_text
        },
        0.14,
    )
}

pub fn gain_fill() -> Hsla {
    let base = active_base();
    rgb(if is_red_up() {
        base.red_fill
    } else {
        base.green_fill
    })
    .into()
}

pub fn gain_on_fill() -> Hsla {
    let base = active_base();
    rgb(if is_red_up() {
        base.red_on_fill
    } else {
        base.green_on_fill
    })
    .into()
}

pub fn loss_fill() -> Hsla {
    let base = active_base();
    rgb(if is_red_up() {
        base.green_fill
    } else {
        base.red_fill
    })
    .into()
}

pub fn loss_on_fill() -> Hsla {
    let base = active_base();
    rgb(if is_red_up() {
        base.green_on_fill
    } else {
        base.red_on_fill
    })
    .into()
}

pub fn chart_grid() -> Hsla {
    if is_dark() {
        hsla_with_alpha(0x1C1C22, 0.75)
    } else {
        hsla_with_alpha(0x8C877B, 0.28)
    }
}

pub fn chart_ref_line() -> Hsla {
    if is_dark() {
        hsla_with_alpha(0x9898A0, 0.45)
    } else {
        hsla_with_alpha(0x45474D, 0.45)
    }
}

pub fn chart_crosshair() -> Hsla {
    if is_dark() {
        hsla_with_alpha(0xE0E0E6, 0.55)
    } else {
        hsla_with_alpha(0x2D3036, 0.50)
    }
}

pub fn chart_hover_band() -> Hsla {
    if is_dark() {
        hsla_with_alpha(0xFFFFFF, 0.05)
    } else {
        hsla_with_alpha(0x17181B, 0.05)
    }
}

fn with_alpha(mut color: Hsla, alpha: f32) -> Hsla {
    color.a = alpha;
    color
}

pub fn volume_gain() -> Hsla {
    with_alpha(gain_color(), if is_dark() { 0.48 } else { 0.42 })
}

pub fn volume_loss() -> Hsla {
    with_alpha(loss_color(), if is_dark() { 0.48 } else { 0.42 })
}

pub fn macd_gain_fading() -> Hsla {
    with_alpha(gain_color(), 0.36)
}

pub fn macd_loss_fading() -> Hsla {
    with_alpha(loss_color(), 0.36)
}

pub fn rsi_band_fill() -> Hsla {
    with_alpha(ma_sma20(), if is_dark() { 0.07 } else { 0.06 })
}

pub fn chart_watermark() -> Hsla {
    with_alpha(text_primary(), if is_dark() { 0.06 } else { 0.05 })
}

pub fn chart_tooltip_bg() -> Hsla {
    with_alpha(bg_elevated(), 0.94)
}

pub fn chart_legend_bg() -> Hsla {
    with_alpha(bg_root(), 0.78)
}

pub fn chart_extended_session_bg() -> Hsla {
    if is_dark() {
        hsla_with_alpha(0xFFFFFF, 0.045)
    } else {
        hsla_with_alpha(0x17181B, 0.045)
    }
}

pub fn chart_session_divider() -> Hsla {
    if is_dark() {
        hsla_with_alpha(0x9898A0, 0.55)
    } else {
        hsla_with_alpha(0x52525B, 0.48)
    }
}

pub fn chart_extended_line() -> Hsla {
    if is_dark() {
        rgb(0x7DD3FC).into()
    } else {
        rgb(0x0369A1).into()
    }
}

pub fn series_color(idx: usize) -> Hsla {
    if idx == 0 {
        return accent_text();
    }
    let aux = active_base().aux_series;
    rgb(aux[(idx - 1) % aux.len()]).into()
}

fn sync_gpui_theme(cx: &mut App) {
    {
        let theme = Theme::global_mut(cx);
        let colors = &mut theme.colors;

        colors.background = bg_root();
        colors.foreground = text_primary();
        colors.border = border_subtle();
        colors.input = bg_surface();
        colors.caret = accent_primary();
        colors.ring = border_focus();
        colors.selection = hsla_with_alpha(active_accent().primary, 0.26);

        colors.accent = accent_bg();
        colors.accent_foreground = text_primary();
        colors.muted = bg_elevated();
        colors.muted_foreground = text_muted();

        colors.primary = accent_primary();
        colors.primary_hover = accent_hover();
        colors.primary_active = accent_active();
        colors.primary_foreground = accent_on_fill();

        colors.secondary = bg_elevated();
        colors.secondary_hover = bg_hover();
        colors.secondary_active = bg_active_tab();
        colors.secondary_foreground = text_primary();

        colors.button = bg_elevated();
        colors.button_hover = bg_hover();
        colors.button_active = bg_active_tab();
        colors.button_foreground = text_primary();

        colors.button_primary = accent_primary();
        colors.button_primary_hover = accent_hover();
        colors.button_primary_active = accent_active();
        colors.button_primary_foreground = accent_on_fill();

        colors.button_secondary = bg_elevated();
        colors.button_secondary_hover = bg_hover();
        colors.button_secondary_active = bg_active_tab();
        colors.button_secondary_foreground = text_secondary();

        colors.popover = bg_surface();
        colors.popover_foreground = text_primary();

        colors.list = bg_surface();
        colors.list_even = bg_root();
        colors.list_head = bg_elevated();
        colors.list_hover = bg_hover();
        colors.list_active = bg_active_tab();
        colors.list_active_border = border_focus();
        colors.list_highlight_foreground = text_primary();

        colors.table = bg_surface();
        colors.table_even = bg_root();
        colors.table_head = bg_elevated();
        colors.table_head_foreground = text_secondary();
        colors.table_hover = bg_hover();
        colors.table_active = bg_active_tab();
        colors.table_active_border = border_focus();
        colors.table_row_border = border_subtle();

        colors.scrollbar = hsla_with_alpha(0x000000, 0.0);
        colors.scrollbar_thumb = hsla_with_alpha(active_base().border_strong, 0.55);
        colors.scrollbar_thumb_hover = hsla_with_alpha(active_accent().border_focus, 0.85);

        colors.link = accent_text();
        colors.link_hover = text_primary();
        colors.link_active = accent_active();

        colors.tab_bar = bg_sidebar();
        colors.tab_bar_segmented = bg_surface();
        colors.tab_active = bg_root();
        colors.tab_foreground = text_secondary();
        colors.tab_active_foreground = text_primary();
        colors.drag_border = border_focus();
        colors.drop_target = accent_bg();

        theme.radius = px(8.0);
        theme.radius_lg = px(14.0);
        theme.window_radius = px(12.0);
        theme.shadow = true;

        theme.tokens = ThemeTokens::from(&theme.colors);
    }

    Theme::sync_base(cx);
    cx.refresh_windows();
}

/// 应用 Folio 明暗主题并同步刷新 GPUI Base 层与全部窗口（保留当前市场强调色）。
pub fn apply_folio_theme(mode: ThemeMode, cx: &mut App) {
    Theme::change(mode, None, cx);
    IS_DARK_MODE.store(mode.is_dark(), Ordering::Relaxed);
    let _ = MONO_FONT.get_or_init(|| Theme::global(cx).mono_font_family.clone());
    sync_gpui_theme(cx);
}

/// 根据当前标的市场自动切换主题强调色与涨跌色：美股翡翠绿（绿涨红跌），A股/港股绯红（红涨绿跌）。
pub fn apply_market_region(region: MarketRegion, cx: &mut App) {
    let next_red_up = region.is_red_up();
    if is_red_up() != next_red_up {
        IS_RED_UP.store(next_red_up, Ordering::Relaxed);
        sync_gpui_theme(cx);
    }
}

/// 切换 Agent 模式专属主题色（国金证券主题蓝），退出时自动恢复市场自适应强调色。
pub fn set_agent_view_accent(enabled: bool, cx: &mut App) {
    if is_agent_view_accent() != enabled {
        IS_AGENT_VIEW_ACCENT.store(enabled, Ordering::Relaxed);
        sync_gpui_theme(cx);
    }
}

pub fn toggle_theme_mode(cx: &mut App) -> ThemeMode {
    let next = if is_dark() {
        ThemeMode::Light
    } else {
        ThemeMode::Dark
    };
    apply_folio_theme(next, cx);
    next
}

pub fn icon(name: IconName, size_px: f32, color: Hsla) -> impl IntoElement {
    svg()
        .path(name.path())
        .flex_shrink_0()
        .size(px(size_px))
        .text_color(color)
}

pub fn icon_xs(name: IconName, color: Hsla) -> impl IntoElement {
    icon(name, 12.0, color)
}

pub fn icon_sm(name: IconName, color: Hsla) -> impl IntoElement {
    icon(name, 14.0, color)
}

pub fn icon_md(name: IconName, color: Hsla) -> impl IntoElement {
    icon(name, 16.0, color)
}

/// 左侧边栏切换图标：展开时显示左侧实心填充版，收起时显示空心轮廓版。
pub fn panel_left_icon(is_open: bool, size_px: f32, color: Hsla) -> impl IntoElement {
    let path: SharedString = if is_open {
        SharedString::from(PANEL_LEFT_FILLED_PATH)
    } else {
        IconName::PanelLeft.path()
    };
    svg()
        .path(path)
        .flex_shrink_0()
        .size(px(size_px))
        .text_color(color)
}

/// 右侧边栏切换图标：展开时显示右侧实心填充版，收起时显示空心轮廓版。
pub fn panel_right_icon(is_open: bool, size_px: f32, color: Hsla) -> impl IntoElement {
    let path: SharedString = if is_open {
        SharedString::from(PANEL_RIGHT_FILLED_PATH)
    } else {
        IconName::PanelRight.path()
    };
    svg()
        .path(path)
        .flex_shrink_0()
        .size(px(size_px))
        .text_color(color)
}

/// 侧边栏双向抽屉展开/收起宽度与透明度动画容器（200ms 展开 / 180ms 收起，`ease_out_cubic`）。
///
/// 仅用于贴边直边侧栏的宽度折叠动画（外层无圆角，因此内部 `.overflow_hidden()` 不会产生圆角刺穿）。
/// 底层 `EffectTransition` / `with_animation` 自动尊重 `App::reduce_motion()`。
pub fn sidebar_transition(
    id: impl Into<ElementId>,
    is_open: bool,
    anim_seq: usize,
    full_width_px: f32,
    child: impl IntoElement + 'static,
) -> impl IntoElement {
    let wrapper = div()
        .h_full()
        .overflow_hidden()
        .flex_shrink_0()
        .child(child);
    if anim_seq == 0 {
        return wrapper
            .w(px(if is_open { full_width_px } else { 0.0 }))
            .into_any_element();
    }
    if is_open {
        EffectTransition::new(Duration::from_millis(MOTION_DURATION_SIDEBAR_OPEN_MS))
            .ease(ease_out_cubic)
            .width(px(0.0), px(full_width_px))
            .fade(0.0, 1.0)
            .apply(wrapper, id)
            .into_any_element()
    } else {
        EffectTransition::new(Duration::from_millis(MOTION_DURATION_SIDEBAR_CLOSE_MS))
            .ease(ease_out_cubic)
            .width(px(full_width_px), px(0.0))
            .fade(1.0, 0.0)
            .apply(wrapper, id)
            .into_any_element()
    }
}

/// 抽屉或折叠面板展开时的短促位移与淡入过渡（单次过渡，无循环动画，无矩形裁切）。
///
/// 建议 `duration_ms` 保持在 `120..=200ms`，函数内部硬钳制上限为 [`MOTION_DURATION_MAX_MS`]（`300ms`）。
/// 底层自动尊重 `App::reduce_motion()`。
pub fn panel_reveal_transition(
    id: impl Into<ElementId>,
    from_y_px: f32,
    duration_ms: u64,
    child: impl IntoElement + 'static,
) -> impl IntoElement {
    let inner = div().w_full().min_w_0().relative().child(child);
    EffectTransition::new(Duration::from_millis(
        duration_ms.min(MOTION_DURATION_MAX_MS),
    ))
    .ease(ease_out_cubic)
    .slide_y(px(from_y_px), px(0.0))
    .fade(0.0, 1.0)
    .apply(inner, id)
}

/// 浮层或弹出菜单出现时的轻柔位移与淡入过渡（120ms，`ease_out_cubic`，不破坏父级定位与圆角）。
///
/// 底层自动尊重 `App::reduce_motion()`。
pub fn popover_reveal_transition(
    id: impl Into<ElementId>,
    from_y_px: f32,
    child: impl IntoElement + 'static,
) -> impl IntoElement {
    let inner = div().relative().child(child);
    EffectTransition::new(Duration::from_millis(MOTION_DURATION_POPOVER_MS))
        .ease(ease_out_cubic)
        .slide_y(px(from_y_px), px(0.0))
        .fade(0.0, 1.0)
        .apply(inner, id)
}

/// 右侧 Stage 步骤切换时的轻滑与淡入过渡（160ms，`ease_out_cubic`，8px 水平偏移，无矩形裁切）。
///
/// 外层保留 `size_full().min_h_0().min_w_0().flex().flex_col()`，不破坏内部 `flex_1()` 与定高 `uniform_list`。
/// 底层自动尊重 `App::reduce_motion()`。
pub fn stage_switch_transition(
    id: impl Into<ElementId>,
    child: impl IntoElement + 'static,
) -> impl IntoElement {
    let inner = div()
        .size_full()
        .min_h_0()
        .min_w_0()
        .relative()
        .flex()
        .flex_col()
        .child(child);
    EffectTransition::new(Duration::from_millis(MOTION_DURATION_STAGE_MS))
        .ease(ease_out_cubic)
        .slide_x(px(8.0), px(0.0))
        .fade(0.0, 1.0)
        .apply(inner, id)
}

/// 工作区模式切换过渡（180ms，`ease_out_cubic`，淡入 + 4px 轻滑，无矩形裁切）。
///
/// `anim_seq == 0` 时跳过首帧入场动画。外层保留 `size_full().min_h_0().min_w_0().flex().flex_col()`。
/// 底层自动尊重 `App::reduce_motion()`。
pub fn mode_switch_transition(
    id: impl Into<ElementId>,
    anim_seq: usize,
    child: impl IntoElement + 'static,
) -> impl IntoElement {
    let inner = div()
        .size_full()
        .min_h_0()
        .min_w_0()
        .relative()
        .flex()
        .flex_col()
        .child(child);
    if anim_seq == 0 {
        return inner.into_any_element();
    }
    EffectTransition::new(Duration::from_millis(MOTION_DURATION_MODE_MS))
        .ease(ease_out_cubic)
        .slide_y(px(4.0), px(0.0))
        .fade(0.0, 1.0)
        .apply(inner, id)
        .into_any_element()
}

/// 子 Tab / 分段内容切换过渡（140ms，`ease_out_cubic`，淡入 + 4px 轻滑，无矩形裁切）。
///
/// 外层保留 `size_full().min_h_0().min_w_0().flex().flex_col()`，不破坏内部 `flex_1()` 与定高 `uniform_list`。
/// 适用于设置分类、行情/财报/估值 Tab、三大财报子表、研报子 Tab、JSON 视图模式切换、左侧栏分段切换。
/// 底层自动尊重 `App::reduce_motion()`。
pub fn tab_switch_transition(
    id: impl Into<ElementId>,
    child: impl IntoElement + 'static,
) -> impl IntoElement {
    let inner = div()
        .size_full()
        .min_h_0()
        .min_w_0()
        .relative()
        .flex()
        .flex_col()
        .child(child);
    EffectTransition::new(Duration::from_millis(MOTION_DURATION_TAB_MS))
        .ease(ease_out_cubic)
        .slide_y(px(4.0), px(0.0))
        .fade(0.0, 1.0)
        .apply(inner, id)
}

/// 内容块展开与结果出现过渡（150ms，`ease_out_cubic`，淡入 + -4px 下滑，无矩形裁切）。
///
/// 适用于展开的内容区块、AI 解释面板、连接测试报告、审批条与错误提示卡初次出现。
/// 底层自动尊重 `App::reduce_motion()`。
pub fn section_reveal_transition(
    id: impl Into<ElementId>,
    child: impl IntoElement + 'static,
) -> impl IntoElement {
    let inner = div().w_full().min_w_0().relative().child(child);
    EffectTransition::new(Duration::from_millis(MOTION_DURATION_SECTION_MS))
        .ease(ease_out_cubic)
        .slide_y(px(-4.0), px(0.0))
        .fade(0.0, 1.0)
        .apply(inner, id)
}

/// 右侧详情抽屉或图表侧轨进入过渡（160ms，`ease_out_cubic`，水平轻滑 + 淡入，无矩形裁切）。
///
/// `from_x_px` 为起始水平偏移（正值从右侧轻滑进入，负值从左侧进入）。
/// 外层保留 `h_full().min_h_0().min_w_0().flex().flex_col()`，不破坏纵向滚动与 `flex_1()` 布局。
/// 底层自动尊重 `App::reduce_motion()`。
pub fn side_drawer_transition(
    id: impl Into<ElementId>,
    from_x_px: f32,
    child: impl IntoElement + 'static,
) -> impl IntoElement {
    let inner = div()
        .h_full()
        .min_h_0()
        .min_w_0()
        .relative()
        .flex()
        .flex_col()
        .child(child);
    EffectTransition::new(Duration::from_millis(MOTION_DURATION_DRAWER_MS))
        .ease(ease_out_cubic)
        .slide_x(px(from_x_px), px(0.0))
        .fade(0.0, 1.0)
        .apply(inner, id)
}

/// 判定字符是否为 CommonMark 规则下的标点或符号（非空白且非字母/汉字/数字）。
fn is_md_punct_or_symbol(ch: char) -> bool {
    !ch.is_alphanumeric() && !ch.is_whitespace()
}

/// 统计字节位置之前紧邻的连续反斜杠数量，用于判断当前字符是否已被转义。
fn trailing_backslashes(chars: &[(usize, char)], idx: usize) -> usize {
    let mut count = 0usize;
    let mut i = idx;
    while i > 0 && chars[i - 1].1 == '\\' {
        count += 1;
        i -= 1;
    }
    count
}

fn is_escaped_at(chars: &[(usize, char)], idx: usize) -> bool {
    trailing_backslashes(chars, idx) % 2 == 1
}

/// 查找从 `start` 开始的反引号行内代码 span 闭合位置，返回 `(open_end, close_start, close_end)`（字符索引）。
/// 若同行内找不到相同长度的闭合反引号序列，返回 `None`，避免孤立反引号吞没后续文本。
fn find_inline_code_span(chars: &[(usize, char)], start: usize) -> Option<(usize, usize, usize)> {
    let n = chars.len();
    let mut open_len = 0usize;
    while start + open_len < n && chars[start + open_len].1 == '`' {
        open_len += 1;
    }
    if open_len == 0 {
        return None;
    }
    let mut i = start + open_len;
    while i < n {
        if chars[i].1 == '`' {
            let mut run = 0usize;
            while i + run < n && chars[i + run].1 == '`' {
                run += 1;
            }
            if run == open_len {
                return Some((start + open_len, i, i + run));
            }
            i += run;
        } else {
            i += 1;
        }
    }
    None
}

/// 检测围栏代码块开启/闭合标记（允许前导最多 3 个空格，3 个及以上 `` ` `` 或 `~`）。
fn parse_fence_line(line: &str) -> Option<(char, usize, &str)> {
    let mut spaces = 0usize;
    let mut rest = line;
    for ch in line.chars() {
        if ch == ' ' && spaces < 3 {
            spaces += 1;
            rest = &rest[1..];
        } else {
            break;
        }
    }
    let first = rest.chars().next()?;
    if first != '`' && first != '~' {
        return None;
    }
    let count = rest.chars().take_while(|&c| c == first).count();
    if count < 3 {
        return None;
    }
    let info = &rest[count * first.len_utf8()..];
    Some((first, count, info))
}

/// 判断 `$...$` 内部文本是否为真正的行内 LaTeX 数学公式（而非金融美元金额）。
fn looks_like_inline_math(inner: &str) -> bool {
    if inner.is_empty() || inner.chars().count() > 160 {
        return false;
    }
    if inner.contains("**") {
        return false;
    }
    let trimmed = inner.trim();
    if trimmed.is_empty() {
        return false;
    }

    let has_latex_cmd = {
        let mut chars = inner.chars().peekable();
        let mut found = false;
        while let Some(c) = chars.next() {
            if c == '\\' && chars.peek().is_some_and(|n| n.is_ascii_alphabetic()) {
                found = true;
                break;
            }
        }
        found
    };

    if (inner.starts_with(char::is_whitespace) || inner.ends_with(char::is_whitespace))
        && !has_latex_cmd
    {
        return false;
    }

    // 检查是否含中文正文标点（处于 `\text{...}` 内部的允许，外部的视为自然语言句子而非公式）
    let mut brace_depth = 0usize;
    let mut has_naked_cjk = false;
    let chars: Vec<char> = inner.chars().collect();
    let mut idx = 0usize;
    while idx < chars.len() {
        let c = chars[idx];
        if c == '\\' {
            idx += 2;
            continue;
        }
        if c == '{' {
            brace_depth += 1;
        } else if c == '}' {
            brace_depth = brace_depth.saturating_sub(1);
        } else if brace_depth == 0 {
            if matches!(
                c,
                '；' | '。'
                    | '？'
                    | '！'
                    | '：'
                    | '，'
                    | '、'
                    | '→'
                    | '（'
                    | '）'
                    | '“'
                    | '”'
                    | '"'
            ) {
                return false;
            }
            if !c.is_ascii() && !is_math_unicode_char(c) {
                has_naked_cjk = true;
            }
        }
        idx += 1;
    }

    if has_latex_cmd {
        return true;
    }
    if has_naked_cjk {
        return false;
    }

    let first = trimmed.chars().next().unwrap_or(' ');
    if first.is_ascii_digit() {
        // 类似 `$11.41B`、`8.463B → 8.468B` 必须判定为货币而非公式；仅含纯数学运算式如 `1 - g/ROE` 才视为公式
        if !trimmed.is_ascii() {
            return false;
        }
        let has_math_op = trimmed
            .chars()
            .any(|c| matches!(c, '=' | '/' | '^' | '_' | '<' | '>' | '*' | '+' | '-'));
        if !has_math_op {
            return false;
        }
        let is_currency_suffix = trimmed.ends_with('B')
            || trimmed.ends_with('M')
            || trimmed.ends_with('K')
            || trimmed.ends_with('T');
        if is_currency_suffix && !trimmed.contains('=') && !trimmed.contains('/') {
            return false;
        }
        return trimmed
            .chars()
            .all(|c| is_valid_math_ascii(c) || c.is_whitespace());
    }

    if !trimmed
        .chars()
        .all(|c| is_valid_math_ascii(c) || is_math_unicode_char(c) || c.is_whitespace())
    {
        return false;
    }

    let has_struct_op = trimmed.chars().any(|c| {
        matches!(
            c,
            '/' | '='
                | '^'
                | '_'
                | '+'
                | '-'
                | '*'
                | '<'
                | '>'
                | '('
                | '×'
                | '·'
                | '÷'
                | '≈'
                | '≤'
                | '≥'
                | '≠'
        )
    });
    if has_struct_op {
        return true;
    }

    // 简短单变量或核心金融变量缩写（如 `$g$`, `$ROE$`, `$WACC$`）
    let no_space = !trimmed.contains(char::is_whitespace);
    no_space && trimmed.chars().count() <= 10 && trimmed.chars().all(|c| c.is_ascii_alphanumeric())
}

fn is_valid_math_ascii(c: char) -> bool {
    c.is_ascii_alphanumeric()
        || matches!(
            c,
            '+' | '-'
                | '*'
                | '/'
                | '='
                | '^'
                | '_'
                | '('
                | ')'
                | '['
                | ']'
                | '{'
                | '}'
                | '<'
                | '>'
                | '|'
                | ','
                | '.'
                | '%'
                | '!'
                | '\''
        )
}

fn is_math_unicode_char(c: char) -> bool {
    matches!(
        c,
        'α'..='ω'
            | 'Α'..='Ω'
            | '×'
            | '÷'
            | '±'
            | '∓'
            | '≈'
            | '≠'
            | '≤'
            | '≥'
            | '∑'
            | '∏'
            | '∫'
            | '√'
            | '∞'
            | '∂'
            | '∇'
            | '·'
            | '−'
            | '∈'
            | '∉'
            | '⊂'
            | '⊆'
            | '∪'
            | '∩'
            | '∀'
            | '∃'
    )
}

/// 阶段 A：智能区分金融货币 `$`（转义为 `\$`）与真正的行内公式 `$...$` / `\(...\)`（保留并标记保护区间）。
fn process_inline_math_and_dollars(line: &str) -> (String, Vec<(usize, usize)>) {
    let chars: Vec<(usize, char)> = line.char_indices().collect();
    let n = chars.len();
    let mut out = String::with_capacity(line.len() + 16);
    let mut protected_ranges: Vec<(usize, usize)> = Vec::new();
    let is_table_line = line.trim_start().starts_with('|');

    // 先标记行内代码 span，保证代码反引号内 `$` 与 `\(` 原样不动
    let mut in_code = vec![false; n];
    let mut scan = 0usize;
    while scan < n {
        if chars[scan].1 == '`' {
            if let Some((_, _, close_end)) = find_inline_code_span(&chars, scan) {
                for flag in &mut in_code[scan..close_end] {
                    *flag = true;
                }
                scan = close_end;
                continue;
            }
            while scan < n && chars[scan].1 == '`' {
                scan += 1;
            }
        } else {
            scan += 1;
        }
    }

    let mut i = 0usize;
    while i < n {
        let (byte_pos, ch) = chars[i];
        if in_code[i] {
            out.push(ch);
            i += 1;
            continue;
        }

        // 处理 `\(...\)` 行内公式语法
        if ch == '\\'
            && !is_escaped_at(&chars, i)
            && i + 1 < n
            && chars[i + 1].1 == '('
            && !in_code[i + 1]
        {
            let mut j = i + 2;
            let mut close_idx: Option<usize> = None;
            while j + 1 < n {
                if in_code[j] {
                    j += 1;
                    continue;
                }
                if is_table_line && chars[j].1 == '|' && !is_escaped_at(&chars, j) {
                    break;
                }
                if chars[j].1 == '\\'
                    && !is_escaped_at(&chars, j)
                    && chars[j + 1].1 == ')'
                    && !in_code[j + 1]
                {
                    close_idx = Some(j);
                    break;
                }
                j += 1;
            }
            if let Some(c_idx) = close_idx {
                let inner_start = chars[i + 2].0;
                let inner_end = chars[c_idx].0;
                let inner = &line[inner_start..inner_end];
                if looks_like_inline_math(inner) {
                    let out_start = out.len();
                    out.push('$');
                    out.push_str(inner);
                    out.push('$');
                    protected_ranges.push((out_start, out.len()));
                    i = c_idx + 2;
                    continue;
                }
            }
        }

        if ch == '$' && !is_escaped_at(&chars, i) {
            let prev_is_dollar = i > 0 && chars[i - 1].1 == '$';
            let next_is_dollar = i + 1 < n && chars[i + 1].1 == '$';
            if prev_is_dollar || next_is_dollar {
                out.push_str("\\$");
                i += 1;
                continue;
            }

            let mut j = i + 1;
            let mut matched_end: Option<usize> = None;
            while j < n {
                if in_code[j] {
                    j += 1;
                    continue;
                }
                if is_table_line && chars[j].1 == '|' && !is_escaped_at(&chars, j) {
                    break;
                }
                if chars[j].1 == '$' && !is_escaped_at(&chars, j) {
                    let close_next_is_dollar = j + 1 < n && chars[j + 1].1 == '$';
                    if close_next_is_dollar {
                        break;
                    }
                    let inner_start = byte_pos + 1;
                    let inner_end = chars[j].0;
                    if looks_like_inline_math(&line[inner_start..inner_end]) {
                        matched_end = Some(j);
                    }
                    break;
                }
                j += 1;
            }

            if let Some(end_idx) = matched_end {
                let end_byte = chars[end_idx].0 + 1;
                let out_start = out.len();
                out.push_str(&line[byte_pos..end_byte]);
                protected_ranges.push((out_start, out.len()));
                i = end_idx + 1;
                continue;
            }

            out.push_str("\\$");
            i += 1;
            continue;
        }

        out.push(ch);
        i += 1;
    }

    (out, protected_ranges)
}

/// 检查位置 `idx` 是否恰好是一个合法的成对双星号 `**` 边界（前后字符均不为 `*` 且自身未转义）。
fn is_exact_double_star(chars: &[(usize, char)], in_code: &[bool], idx: usize) -> bool {
    let n = chars.len();
    if idx + 1 >= n || in_code[idx] || in_code[idx + 1] {
        return false;
    }
    if chars[idx].1 != '*' || chars[idx + 1].1 != '*' {
        return false;
    }
    if is_escaped_at(chars, idx) {
        return false;
    }
    if idx > 0 && chars[idx - 1].1 == '*' {
        return false;
    }
    if idx + 2 < n && chars[idx + 2].1 == '*' {
        return false;
    }
    true
}

/// 阶段 B：将违反 CommonMark 左右定界符规则（如中文/字母紧邻标点的 `**"内容"**`）的
/// 同行成对 `**...**` 转为等价的原生 `<strong>...</strong>` 标签，绕过 flanking 限制。
fn fix_non_flanking_bold_in_line(line: &str, protected_byte_ranges: &[(usize, usize)]) -> String {
    let chars: Vec<(usize, char)> = line.char_indices().collect();
    let n = chars.len();
    if n < 5 {
        return line.to_string();
    }

    let mut in_protected = vec![false; n];
    if !protected_byte_ranges.is_empty() {
        for (idx, (b, _)) in chars.iter().enumerate() {
            if protected_byte_ranges
                .iter()
                .any(|(start, end)| *b >= *start && *b < *end)
            {
                in_protected[idx] = true;
            }
        }
    }
    let mut scan = 0usize;
    while scan < n {
        if chars[scan].1 == '`' {
            if let Some((_, _, close_end)) = find_inline_code_span(&chars, scan) {
                for flag in &mut in_protected[scan..close_end] {
                    *flag = true;
                }
                scan = close_end;
                continue;
            }
            while scan < n && chars[scan].1 == '`' {
                scan += 1;
            }
        } else {
            scan += 1;
        }
    }

    let is_table_line = line.trim_start().starts_with('|');
    let mut out = String::with_capacity(line.len() + 16);
    let mut i = 0usize;

    while i < n {
        if is_exact_double_star(&chars, &in_protected, i) {
            let content_start = i + 2;
            // CommonMark opening `**` 后紧邻不能为空白；表格行也不能直接跨过管道符
            let valid_open = content_start < n
                && !chars[content_start].1.is_whitespace()
                && !(is_table_line
                    && chars[content_start].1 == '|'
                    && !is_escaped_at(&chars, content_start));

            if valid_open {
                let mut j = content_start;
                let mut matched_close: Option<usize> = None;
                while j + 1 < n {
                    if in_protected[j] {
                        j += 1;
                        continue;
                    }
                    if is_table_line && chars[j].1 == '|' && !is_escaped_at(&chars, j) {
                        break;
                    }
                    if is_exact_double_star(&chars, &in_protected, j) {
                        if j > content_start && !chars[j - 1].1.is_whitespace() {
                            matched_close = Some(j);
                        }
                        break;
                    }
                    j += 1;
                }

                if let Some(close_idx) = matched_close {
                    let prev_before_open = (i > 0).then(|| chars[i - 1].1);
                    let first_inner = Some(chars[content_start].1);
                    let last_inner = Some(chars[close_idx - 1].1);
                    let next_after_close = (close_idx + 2 < n).then(|| chars[close_idx + 2].1);

                    let open_fails = prev_before_open.is_some_and(char::is_alphanumeric)
                        && first_inner.is_some_and(is_md_punct_or_symbol);
                    let close_fails = last_inner.is_some_and(is_md_punct_or_symbol)
                        && next_after_close.is_some_and(char::is_alphanumeric);

                    let end_byte = if close_idx + 2 < n {
                        chars[close_idx + 2].0
                    } else {
                        line.len()
                    };

                    if open_fails || close_fails {
                        let inner_start_byte = chars[content_start].0;
                        let inner_end_byte = chars[close_idx].0;
                        out.push_str("<strong>");
                        out.push_str(&line[inner_start_byte..inner_end_byte]);
                        out.push_str("</strong>");
                    } else {
                        out.push_str(&line[chars[i].0..end_byte]);
                    }
                    i = close_idx + 2;
                    continue;
                }
            }

            out.push_str("**");
            i += 2;
            continue;
        }

        out.push(chars[i].1);
        i += 1;
    }

    out
}

/// 预处理送入 `TextView::markdown` 的金融 Markdown 文本：
/// 1. 识别并规范化独立块级公式（`$$...$$` / `\[...\]`）与行内公式（`$...$` / `\(...\)`），同时将金融货币 `$` 转义为 `\$`；
/// 2. 修复紧邻中文字符与标点符号的 `**...**`（绕过 CommonMark 严格 flanking 定界符限制，确保加粗稳定渲染）。
pub(crate) fn preprocess_markdown_for_gpui(source: &str) -> String {
    if !source.contains('$')
        && !source.contains("**")
        && !source.contains("\\[")
        && !source.contains("\\(")
    {
        return source.to_string();
    }

    let mut out = String::with_capacity(source.len() + 48);
    let mut fence: Option<(char, usize)> = None;
    let mut display_math_end: Option<&'static str> = None;

    for raw_segment in source.split_inclusive('\n') {
        let (line, ending) = if let Some(stripped) = raw_segment.strip_suffix("\r\n") {
            (stripped, "\r\n")
        } else if let Some(stripped) = raw_segment.strip_suffix('\n') {
            (stripped, "\n")
        } else {
            (raw_segment, "")
        };

        if let Some((open_ch, open_len)) = fence {
            out.push_str(line);
            out.push_str(ending);
            if let Some((ch, len, rest)) = parse_fence_line(line)
                && ch == open_ch
                && len >= open_len
                && rest.trim().is_empty()
            {
                fence = None;
            }
            continue;
        }

        if let Some(end_marker) = display_math_end {
            if line.trim() == end_marker {
                out.push_str("$$\n");
                display_math_end = None;
            } else {
                out.push_str(line);
                out.push_str(ending);
            }
            continue;
        }

        if let Some((ch, len, info)) = parse_fence_line(line)
            && (ch == '~' || !info.contains('`'))
        {
            fence = Some((ch, len));
            out.push_str(line);
            out.push_str(ending);
            continue;
        }

        let trimmed = line.trim();
        if trimmed == "$$" || trimmed == "\\[" {
            if !out.is_empty() && !out.ends_with("\n\n") {
                if !out.ends_with('\n') {
                    out.push('\n');
                }
                out.push('\n');
            }
            out.push_str("$$\n");
            display_math_end = Some(if trimmed == "$$" { "$$" } else { "\\]" });
            continue;
        }

        if let Some(inner) = extract_single_line_display_math(trimmed) {
            if !out.is_empty() && !out.ends_with("\n\n") {
                if !out.ends_with('\n') {
                    out.push('\n');
                }
                out.push('\n');
            }
            out.push_str("$$\n");
            out.push_str(inner);
            out.push_str("\n$$");
            if !ending.is_empty() {
                out.push_str(ending);
            } else {
                out.push('\n');
            }
            continue;
        }

        let (stage_a, protected_ranges) = process_inline_math_and_dollars(line);
        let stage_b = fix_non_flanking_bold_in_line(&stage_a, &protected_ranges);
        out.push_str(&stage_b);
        out.push_str(ending);
    }

    if display_math_end.is_some() {
        if !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str("$$\n");
    }

    out
}

fn extract_single_line_display_math(trimmed: &str) -> Option<&str> {
    if let Some(rest) = trimmed.strip_prefix("$$")
        && let Some(inner) = rest.strip_suffix("$$")
    {
        let inner = inner.trim();
        if !inner.is_empty() {
            return Some(inner);
        }
    }
    if let Some(rest) = trimmed.strip_prefix("\\[")
        && let Some(inner) = rest.strip_suffix("\\]")
    {
        let inner = inner.trim();
        if !inner.is_empty() {
            return Some(inner);
        }
    }
    None
}

pub(crate) fn looks_like_numeric_cell(text: &str) -> bool {
    let t = text.trim();
    if t.is_empty() || t == "-" || t == "--" || t == "N/A" {
        return true;
    }
    let has_digit = t.chars().any(|c| c.is_ascii_digit());
    if !has_digit {
        return false;
    }
    t.chars().all(|c| {
        c.is_ascii_digit()
            || matches!(
                c,
                '.' | ','
                    | '+'
                    | '-'
                    | '%'
                    | '$'
                    | '¥'
                    | '€'
                    | '£'
                    | 'B'
                    | 'M'
                    | 'K'
                    | 'T'
                    | 'x'
                    | 'X'
                    | '('
                    | ')'
                    | ' '
                    | '▲'
                    | '▼'
                    | 'H'
            )
    })
}

fn extract_table_inline_nodes(
    nodes: &[markdown_ast::Node],
    text: &mut String,
    is_bold: &mut bool,
    is_code: &mut bool,
    html_bold_depth: &mut usize,
) {
    for node in nodes {
        match node {
            markdown_ast::Node::Text(t) => {
                if *html_bold_depth > 0 {
                    *is_bold = true;
                }
                text.push_str(&t.value);
            }
            markdown_ast::Node::Strong(s) => {
                *is_bold = true;
                extract_table_inline_nodes(&s.children, text, is_bold, is_code, html_bold_depth);
            }
            markdown_ast::Node::Emphasis(e) => {
                extract_table_inline_nodes(&e.children, text, is_bold, is_code, html_bold_depth);
            }
            markdown_ast::Node::Delete(d) => {
                extract_table_inline_nodes(&d.children, text, is_bold, is_code, html_bold_depth);
            }
            markdown_ast::Node::InlineCode(c) => {
                if *html_bold_depth > 0 {
                    *is_bold = true;
                }
                *is_code = true;
                text.push_str(&c.value);
            }
            markdown_ast::Node::Link(l) => {
                extract_table_inline_nodes(&l.children, text, is_bold, is_code, html_bold_depth);
            }
            markdown_ast::Node::Image(img) => {
                if !img.alt.is_empty() {
                    text.push_str(&img.alt);
                }
            }
            markdown_ast::Node::Break(_) => {
                text.push(' ');
            }
            markdown_ast::Node::InlineMath(m) => {
                if *html_bold_depth > 0 {
                    *is_bold = true;
                }
                text.push_str(&crate::math_render::format_latex_plain_unicode(&m.value));
            }
            markdown_ast::Node::Html(h) => {
                let tag = h.value.trim().to_ascii_lowercase();
                if tag == "<strong>"
                    || tag == "<b>"
                    || tag.starts_with("<strong ")
                    || tag.starts_with("<b ")
                {
                    *html_bold_depth += 1;
                    *is_bold = true;
                } else if tag == "</strong>" || tag == "</b>" {
                    *html_bold_depth = html_bold_depth.saturating_sub(1);
                } else if tag == "<br>" || tag == "<br/>" || tag == "<br />" {
                    text.push(' ');
                }
            }
            _ => {}
        }
    }
}

fn extract_table_cell(cell: &markdown_ast::TableCell) -> crate::report_table::ReportTableCell {
    let mut text = String::new();
    let mut is_bold = false;
    let mut is_code = false;
    let mut html_bold_depth = 0usize;
    extract_table_inline_nodes(
        &cell.children,
        &mut text,
        &mut is_bold,
        &mut is_code,
        &mut html_bold_depth,
    );
    crate::report_table::ReportTableCell {
        text: text.trim().to_string(),
        is_bold,
        is_code,
    }
}

fn map_table_align(align: markdown_ast::AlignKind) -> crate::report_table::ReportTableAlign {
    match align {
        markdown_ast::AlignKind::Left => crate::report_table::ReportTableAlign::Left,
        markdown_ast::AlignKind::Center => crate::report_table::ReportTableAlign::Center,
        markdown_ast::AlignKind::Right => crate::report_table::ReportTableAlign::Right,
        markdown_ast::AlignKind::None => crate::report_table::ReportTableAlign::None,
    }
}

struct ScrollableMarkdownTablePlugin;

impl MarkdownPlugin for ScrollableMarkdownTablePlugin {
    fn is_block(&self) -> bool {
        true
    }

    fn name(&self) -> &str {
        "folio-scrollable-table"
    }

    fn parse(
        &self,
        node: &markdown_ast::Node,
        cx: &MarkdownParseContext<'_>,
    ) -> Option<MarkdownNode> {
        let markdown_ast::Node::Table(table) = node else {
            return None;
        };

        let mut rows = Vec::with_capacity(table.children.len());
        for row_node in &table.children {
            if let markdown_ast::Node::TableRow(row) = row_node {
                let cells = row
                    .children
                    .iter()
                    .filter_map(|c| match c {
                        markdown_ast::Node::TableCell(tc) => Some(extract_table_cell(tc)),
                        _ => None,
                    })
                    .collect::<Vec<_>>();
                rows.push(cells);
            }
        }
        if rows.is_empty() {
            return None;
        }

        let col_count = rows
            .iter()
            .map(|r| r.len())
            .max()
            .unwrap_or(0)
            .max(table.align.len());
        if col_count == 0 {
            return None;
        }

        let mut hasher = DefaultHasher::new();
        table
            .position
            .as_ref()
            .map(|p| p.start.offset)
            .unwrap_or(0)
            .hash(&mut hasher);
        rows.len().hash(&mut hasher);
        col_count.hash(&mut hasher);
        if let Some(first_row) = rows.first() {
            for c in first_row {
                c.text.hash(&mut hasher);
            }
        }
        if rows.len() > 1
            && let Some(last_row) = rows.last()
        {
            for c in last_row {
                c.text.hash(&mut hasher);
            }
        }
        let scroll_id = hasher.finish();

        let plain_text = rows
            .iter()
            .map(|r| {
                r.iter()
                    .map(|c| c.text.as_str())
                    .collect::<Vec<_>>()
                    .join("\t")
            })
            .collect::<Vec<_>>()
            .join("\n");

        let aligns = table
            .align
            .iter()
            .copied()
            .map(map_table_align)
            .collect::<Vec<_>>();

        let parsed = crate::report_table::ReportTableData::new(scroll_id, aligns, rows);

        let mut md_node = MarkdownNode::new(self.name(), parsed).text(plain_text);
        if let Some(raw_md) = cx.node_source(node) {
            md_node = md_node.markdown(raw_md.to_string());
        }
        Some(md_node)
    }

    fn render(&self, node: &MarkdownNode, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Some(data) = node.data::<crate::report_table::ReportTableData>() else {
            return div().into_any_element();
        };
        crate::report_table::render_report_table(data, window, cx)
    }
}

fn folio_markdown_extensions() -> MarkdownExtensions {
    static MARKDOWN_EXTS: OnceLock<MarkdownExtensions> = OnceLock::new();
    MARKDOWN_EXTS
        .get_or_init(|| {
            MarkdownExtensions::default()
                .plugin(ScrollableMarkdownTablePlugin)
                .plugin(crate::math_render::BlockMathPlugin)
                .plugin(crate::math_render::InlineMathPlugin)
        })
        .clone()
}

fn preprocess_markdown_cached(raw: &str) -> SharedString {
    const MAX_ENTRIES: usize = 64;
    static CACHE: OnceLock<Mutex<Vec<(u64, String, SharedString)>>> = OnceLock::new();

    let mut hasher = DefaultHasher::new();
    raw.hash(&mut hasher);
    let hash = hasher.finish();

    let cache = CACHE.get_or_init(|| Mutex::new(Vec::with_capacity(MAX_ENTRIES)));
    if let Ok(mut guard) = cache.lock() {
        if let Some(pos) = guard.iter().position(|(h, k, _)| *h == hash && k == raw) {
            let entry = guard.remove(pos);
            let out = entry.2.clone();
            guard.push(entry);
            return out;
        }
        let processed: SharedString = preprocess_markdown_for_gpui(raw).into();
        if guard.len() >= MAX_ENTRIES {
            guard.remove(0);
        }
        guard.push((hash, raw.to_string(), processed.clone()));
        return processed;
    }

    preprocess_markdown_for_gpui(raw).into()
}

fn markdown_view_with_size(
    id: impl Into<ElementId>,
    source: impl Into<SharedString>,
    chat: bool,
) -> impl IntoElement {
    let raw: SharedString = source.into();
    let processed: SharedString = preprocess_markdown_cached(raw.as_ref());
    let dark = is_dark();
    let mut table_style = StyleRefinement::default();
    table_style.overflow.x = Some(Overflow::Scroll);

    let style = TextViewStyle {
        is_dark: dark,
        highlight_theme: if dark {
            HighlightTheme::default_dark()
        } else {
            HighlightTheme::default_light()
        },
        paragraph_gap: rems(if chat { 0.55 } else { 0.45 }),
        heading_base_font_size: px(if chat { 15.0 } else { 14.0 }),
        table: table_style,
        ..Default::default()
    };

    let view = TextView::markdown(id, processed)
        .selectable(true)
        .style(style)
        .markdown_extensions(folio_markdown_extensions())
        .text_color(text_primary());
    let view = if chat { view.text_sm() } else { view.text_xs() };

    div().w_full().min_w_0().overflow_hidden().child(view)
}

/// 原生 GPUI Component Markdown 渲染视图（随当前主题自动切换暗/浅语法高亮与正文色，表格支持横向滚动，数学公式结构化渲染）
pub fn markdown_view(
    id: impl Into<ElementId>,
    source: impl Into<SharedString>,
) -> impl IntoElement {
    markdown_view_with_size(id, source, false)
}

/// 对话时间线专用的 Markdown 渲染视图：正文使用更接近阅读器的 `text_sm` 字号与更舒展的段间距。
pub fn markdown_view_chat(
    id: impl Into<ElementId>,
    source: impl Into<SharedString>,
) -> impl IntoElement {
    markdown_view_with_size(id, source, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn relative_luminance(hex: u32) -> f64 {
        let lin = |channel: u32| -> f64 {
            let c = channel as f64 / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        let r = lin((hex >> 16) & 0xFF);
        let g = lin((hex >> 8) & 0xFF);
        let b = lin(hex & 0xFF);
        0.2126 * r + 0.7152 * g + 0.0722 * b
    }

    fn contrast_ratio(fg: u32, bg: u32) -> f64 {
        let l1 = relative_luminance(fg);
        let l2 = relative_luminance(bg);
        let (hi, lo) = if l1 > l2 { (l1, l2) } else { (l2, l1) };
        (hi + 0.05) / (lo + 0.05)
    }

    fn alpha_blend(fg: u32, bg: u32, alpha: f64) -> u32 {
        let mix = |shift: u32| -> u32 {
            let f = ((fg >> shift) & 0xFF) as f64;
            let b = ((bg >> shift) & 0xFF) as f64;
            (f * alpha + b * (1.0 - alpha)).round().clamp(0.0, 255.0) as u32
        };
        (mix(16) << 16) | (mix(8) << 8) | mix(0)
    }

    fn assert_combo_wcag_aa(name: &str, base: &BasePalette, accent: &AccentPalette) {
        let surfaces = [
            ("bg_root", base.bg_root),
            ("bg_sidebar", base.bg_sidebar),
            ("bg_surface", base.bg_surface),
            ("bg_elevated", base.bg_elevated),
            ("bg_active_tab", base.bg_active_tab),
            ("bg_hover", base.bg_hover),
        ];
        let text_roles = [
            ("text_primary", base.text_primary),
            ("text_secondary", base.text_secondary),
            ("text_muted", base.text_muted),
            ("accent_text", accent.text),
            ("green_text", base.green_text),
            ("red_text", base.red_text),
        ];

        for (fg_name, fg) in text_roles {
            for (bg_name, bg) in surfaces {
                let ratio = contrast_ratio(fg, bg);
                assert!(
                    ratio >= 4.5,
                    "[{name}] {fg_name} (#{fg:06X}) on {bg_name} (#{bg:06X}) ratio {ratio:.2} < 4.5"
                );
            }
        }

        let cta_ratio = contrast_ratio(accent.on_fill, accent.primary);
        assert!(
            cta_ratio >= 4.5,
            "[{name}] accent.on_fill on accent.primary ratio {cta_ratio:.2} < 4.5"
        );
        let green_fill_ratio = contrast_ratio(base.green_on_fill, base.green_fill);
        assert!(
            green_fill_ratio >= 4.5,
            "[{name}] green_on_fill on green_fill ratio {green_fill_ratio:.2} < 4.5"
        );
        let red_fill_ratio = contrast_ratio(base.red_on_fill, base.red_fill);
        assert!(
            red_fill_ratio >= 4.5,
            "[{name}] red_on_fill on red_fill ratio {red_fill_ratio:.2} < 4.5"
        );

        let green_badge_bg = alpha_blend(base.green_text, base.bg_surface, 0.14);
        assert!(
            contrast_ratio(base.green_text, green_badge_bg) >= 4.5,
            "[{name}] green_text on green_bg failed WCAG AA"
        );
        let red_badge_bg = alpha_blend(base.red_text, base.bg_surface, 0.14);
        assert!(
            contrast_ratio(base.red_text, red_badge_bg) >= 4.5,
            "[{name}] red_text on red_bg failed WCAG AA"
        );
        let accent_badge_bg = alpha_blend(accent.primary, base.bg_surface, 0.16);
        assert!(
            contrast_ratio(accent.text, accent_badge_bg) >= 4.5,
            "[{name}] accent.text on accent_bg failed WCAG AA"
        );

        for (bg_name, bg) in surfaces {
            let focus_ratio = contrast_ratio(accent.border_focus, bg);
            assert!(
                focus_ratio >= 3.0,
                "[{name}] border_focus on {bg_name} ratio {focus_ratio:.2} < 3.0"
            );
        }

        for (btn_name, btn_bg) in [
            ("button_surface", base.button_surface),
            ("button_surface_hover", base.button_surface_hover),
        ] {
            for (fg_name, fg) in text_roles {
                let ratio = contrast_ratio(fg, btn_bg);
                assert!(
                    ratio >= 4.5,
                    "[{name}] {fg_name} (#{fg:06X}) on {btn_name} (#{btn_bg:06X}) ratio {ratio:.2} < 4.5"
                );
            }
        }
        for (fg_name, fg) in [
            ("text_primary", base.text_primary),
            ("text_secondary", base.text_secondary),
            ("accent_text", accent.text),
            ("green_text", base.green_text),
            ("red_text", base.red_text),
        ] {
            let ratio = contrast_ratio(fg, base.button_surface_active);
            assert!(
                ratio >= 4.5,
                "[{name}] {fg_name} (#{fg:06X}) on button_surface_active ratio {ratio:.2} < 4.5"
            );
        }

        for (ma_name, ma_hex) in [
            ("ma_sma5", base.ma_sma5),
            ("ma_sma10", base.ma_sma10),
            ("ma_sma20", base.ma_sma20),
            ("ma_sma50", base.text_muted),
        ] {
            let ratio = contrast_ratio(ma_hex, base.bg_root);
            assert!(
                ratio >= 3.0,
                "[{name}] {ma_name} (#{ma_hex:06X}) on bg_root ratio {ratio:.2} < 3.0"
            );
        }

        let accent_series_ratio = contrast_ratio(accent.text, base.bg_root);
        assert!(
            accent_series_ratio >= 3.0,
            "[{name}] primary series accent.text on bg_root ratio {accent_series_ratio:.2} < 3.0"
        );
        for (idx, &series_hex) in base.aux_series.iter().enumerate() {
            let ratio = contrast_ratio(series_hex, base.bg_root);
            assert!(
                ratio >= 3.0,
                "[{name}] aux_series[{idx}] (#{series_hex:06X}) on bg_root ratio {ratio:.2} < 3.0"
            );
        }
    }

    #[test]
    fn concentric_radius_and_motion_budget_invariants() {
        assert_eq!(concentric_inner_radius_px(RADIUS_CARD_PX, 4.0), 8.0);
        assert_eq!(concentric_inner_radius_px(RADIUS_ROW_PX, 12.0), 0.0);
        assert_eq!(RADIUS_CARD_PX, 12.0);
        assert_eq!(RADIUS_ROW_PX, 8.0);
        assert_eq!(RADIUS_CONTROL_PX, 8.0);
        assert_eq!(RADIUS_CHIP_PX, 6.0);

        for ms in [
            MOTION_DURATION_POPOVER_MS,
            MOTION_DURATION_TAB_MS,
            MOTION_DURATION_SECTION_MS,
            MOTION_DURATION_STAGE_MS,
            MOTION_DURATION_DRAWER_MS,
            MOTION_DURATION_MODE_MS,
            MOTION_DURATION_SIDEBAR_OPEN_MS,
            MOTION_DURATION_SIDEBAR_CLOSE_MS,
        ] {
            assert!(
                (100..=MOTION_DURATION_MAX_MS).contains(&ms),
                "motion duration {ms}ms out of budget"
            );
        }
    }

    #[test]
    fn all_theme_contrast_pairs_meet_wcag_aa() {
        assert_combo_wcag_aa("DARK × EMERALD (US)", &DARK_BASE, &DARK_EMERALD_ACCENT);
        assert_combo_wcag_aa("DARK × CRIMSON (HK/CN)", &DARK_BASE, &DARK_CRIMSON_ACCENT);
        assert_combo_wcag_aa("DARK × SINOLINK (AGENT)", &DARK_BASE, &DARK_SINOLINK_ACCENT);
        assert_combo_wcag_aa("LIGHT × EMERALD (US)", &LIGHT_BASE, &LIGHT_EMERALD_ACCENT);
        assert_combo_wcag_aa(
            "LIGHT × CRIMSON (HK/CN)",
            &LIGHT_BASE,
            &LIGHT_CRIMSON_ACCENT,
        );
        assert_combo_wcag_aa(
            "LIGHT × SINOLINK (AGENT)",
            &LIGHT_BASE,
            &LIGHT_SINOLINK_ACCENT,
        );
    }

    #[test]
    fn all_used_icons_exist_in_all_assets() {
        let icons = [
            IconName::Activity,
            IconName::BookOpen,
            IconName::Bookmark,
            IconName::Calculator,
            IconName::ChartCandlestick,
            IconName::Check,
            IconName::ChevronDown,
            IconName::ChevronRight,
            IconName::CircleAlert,
            IconName::Columns2,
            IconName::Compass,
            IconName::Cpu,
            IconName::Database,
            IconName::FileText,
            IconName::Layers,
            IconName::LayoutGrid,
            IconName::Loader,
            IconName::Maximize2,
            IconName::Minimize2,
            IconName::Moon,
            IconName::PanelLeft,
            IconName::PanelRight,
            IconName::Plus,
            IconName::RefreshCw,
            IconName::RotateCcw,
            IconName::Rows2,
            IconName::Settings,
            IconName::ShieldCheck,
            IconName::SlidersHorizontal,
            IconName::Square,
            IconName::Sun,
            IconName::Table,
            IconName::Terminal,
            IconName::TrendingUp,
            IconName::X,
        ];
        for icon in icons {
            let path = icon.path();
            let loaded = FolioAssets.load(path.as_ref()).expect("asset load ok");
            let bytes = loaded.unwrap_or_else(|| panic!("missing icon asset: {path}"));
            let svg_str = std::str::from_utf8(bytes.as_ref()).expect("valid utf8 svg");
            assert!(
                svg_str.contains("<svg"),
                "asset {path} does not contain valid <svg tag"
            );
        }
        for custom_path in [PANEL_LEFT_FILLED_PATH, PANEL_RIGHT_FILLED_PATH] {
            let loaded = FolioAssets.load(custom_path).expect("custom asset load ok");
            let bytes = loaded.unwrap_or_else(|| panic!("missing custom asset: {custom_path}"));
            let svg_str = std::str::from_utf8(bytes.as_ref()).expect("valid utf8 svg");
            assert!(svg_str.contains("<svg") && svg_str.contains("fill=\"currentColor\""));
        }
    }

    #[test]
    fn preprocess_markdown_fixes_financial_dollars_and_cjk_bold() {
        // 1. 复现用户反馈的金融研报段落：包含密集美元金额与中文紧邻标点的 **...**
        let sample = concat!(
            "**$11.41B 的总债务上升，是\"账面口径\"的上升，不是\"融资行为\"的上升。**\n",
            "它反映的是**\"重资产化的AI基础设施布局\"**，而不是\"缺钱\"。\n",
            "其中**$11.41B**是关键，**（注）**说明如下。\n",
            "**② 有息债券本金几乎零增长：$8.463B → $8.468B，仅 +$5M。**"
        );
        let processed = preprocess_markdown_for_gpui(sample);

        // 所有正文的美元符号均应被转义为 \$，避免被 markdown-rs math_text 吞为行内公式
        assert!(processed.contains("\\$11.41B"));
        assert!(processed.contains("\\$8.463B"));
        assert!(processed.contains("\\$8.468B"));
        assert!(processed.contains("+\\$5M"));

        // 紧邻中文/标点违反 flanking 规则的 **...** 应转为等价的 <strong>...</strong>
        assert!(processed.contains("是<strong>\"重资产化的AI基础设施布局\"</strong>，"));
        assert!(processed.contains("其中<strong>\\$11.41B</strong>是关键"));
        assert!(processed.contains("，<strong>（注）</strong>说明如下。"));

        // 本身满足 flanking 的段落级 **...** 保留标准写法，仅内部 $ 转义
        assert!(processed.starts_with(
            "**\\$11.41B 的总债务上升，是\"账面口径\"的上升，不是\"融资行为\"的上升。**"
        ));
        assert!(
            processed.ends_with("**② 有息债券本金几乎零增长：\\$8.463B → \\$8.468B，仅 +\\$5M。**")
        );

        // 2. 围栏代码块与行内代码内的 $ 和 ** 必须原样保留
        let code_sample = concat!(
            "正文 `$100` 与 `**\"raw\"**` 保留，但是 **$50** 与中文**\"加粗\"**要修复。\n",
            "```python\n",
            "price = \"$11.41B\"\n",
            "text = '是**\"keep\"**'\n",
            "```\n",
            "~~~markdown\n",
            "$99 **keep**\n",
            "~~~\n",
            "代码块外 $120 正常转义。"
        );
        let code_out = preprocess_markdown_for_gpui(code_sample);
        assert!(code_out.contains("`$100`"));
        assert!(code_out.contains("`**\"raw\"**`"));
        assert!(code_out.contains("**\\$50**"));
        assert!(code_out.contains("中文<strong>\"加粗\"</strong>要修复"));
        assert!(code_out.contains("price = \"$11.41B\""));
        assert!(code_out.contains("text = '是**\"keep\"**'"));
        assert!(code_out.contains("$99 **keep**"));
        assert!(code_out.contains("代码块外 \\$120 正常转义。"));

        // 3. 已转义的 \$、斜体加粗 ***...***、未闭合流式输出及 GFM 表格行边界
        assert_eq!(
            preprocess_markdown_for_gpui("已转义 \\$100 和 ***强调*** 与 **正在输出"),
            "已转义 \\$100 和 ***强调*** 与 **正在输出"
        );
        assert_eq!(
            preprocess_markdown_for_gpui("| **指标** | **$11.41B** |\n| --- | --- |"),
            "| **指标** | **\\$11.41B** |\n| --- | --- |"
        );
        // 流式孤立反引号不能吞没后面整行
        assert_eq!(
            preprocess_markdown_for_gpui("未闭合`反引号后的 $50 与是**\"粗体\"**"),
            "未闭合`反引号后的 \\$50 与是<strong>\"粗体\"</strong>"
        );
    }

    #[test]
    fn markdown_table_width_estimation_triggers_scroll_on_wide_tables() {
        let rows = vec![
            vec![
                crate::report_table::ReportTableCell::header("核心指标项目"),
                crate::report_table::ReportTableCell::header("FY2024"),
                crate::report_table::ReportTableCell::header("FY2025"),
                crate::report_table::ReportTableCell::header(
                    "一段超长的会计口径补充说明用于验证列宽上限限制是否生效",
                ),
            ],
            vec![
                crate::report_table::ReportTableCell::plain("总债务"),
                crate::report_table::ReportTableCell::plain("$9.71B"),
                crate::report_table::ReportTableCell::plain("$10.27B"),
                crate::report_table::ReportTableCell::plain("$11.41B"),
            ],
        ];
        let table = crate::report_table::ReportTableData::new(42, vec![], rows);
        let specs = &table.col_specs;
        assert_eq!(specs.len(), 4);
        assert!(specs[0].min_w > specs[1].min_w);
        assert!(specs[1].is_numeric);
        assert!(specs[3].min_w > specs[0].min_w);
        assert!(specs[3].min_w <= 280.0);
        assert!(specs[3].grow_weight > specs[1].grow_weight * 3.0);
        assert!((table.total_min_w - (specs.iter().map(|s| s.min_w).sum::<f32>() + 2.0)).abs() < 1e-3);

        let cell = markdown_ast::TableCell {
            children: vec![
                markdown_ast::Node::Html(markdown_ast::Html {
                    value: "<strong>".into(),
                    position: None,
                }),
                markdown_ast::Node::Text(markdown_ast::Text {
                    value: "$11.41B".into(),
                    position: None,
                }),
                markdown_ast::Node::Html(markdown_ast::Html {
                    value: "</strong>".into(),
                    position: None,
                }),
            ],
            position: None,
        };
        let extracted = extract_table_cell(&cell);
        assert_eq!(extracted.text, "$11.41B");
        assert!(extracted.is_bold);
    }

    #[test]
    fn preprocess_markdown_preserves_block_and_inline_math_while_escaping_currency() {
        let report = concat!(
            "采用口径：FCFE 近似（可持续分配现金流）\n",
            "$$\\text{FCFE} = \\text{净利润} \\times \\left(1 - \\frac{g}{ROE}\\right)$$\n",
            "其中 $g/ROE$ 为维持增长所需的留存率（权益再投资率）。同时总债务从 $10.27B 升至 **$11.41B**。"
        );
        let out = preprocess_markdown_for_gpui(report);

        assert!(out.contains(
            "\n\n$$\n\\text{FCFE} = \\text{净利润} \\times \\left(1 - \\frac{g}{ROE}\\right)\n$$\n"
        ));
        assert!(out.contains("其中 $g/ROE$ 为维持增长"));
        assert!(out.contains("从 \\$10.27B 升至 **\\$11.41B**"));
        assert!(!out.contains("\\$g/ROE\\$"));

        // 反斜杠括号与中括号语法、多行公式块以及金融金额紧邻场景
        let mixed = concat!(
            "折现公式 \\(r_e = r_f + \\beta(r_m - r_f)\\) 成立，但费用从 $50M 增至 $120M。\n",
            "\\[\n",
            "WACC = \\frac{E}{V} r_e + \\frac{D}{V} r_d (1 - T)\n",
            "\\]"
        );
        let mixed_out = preprocess_markdown_for_gpui(mixed);
        assert!(mixed_out.contains("$r_e = r_f + \\beta(r_m - r_f)$"));
        assert!(mixed_out.contains("\\$50M 增至 \\$120M"));
        assert!(mixed_out.contains("$$\nWACC = \\frac{E}{V} r_e + \\frac{D}{V} r_d (1 - T)\n$$"));
    }
}
