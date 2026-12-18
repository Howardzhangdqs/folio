# Folio UI Design Specification

> **Design Read**: Market-Adaptive Financial Research Desk — 一个面向美股/港股/A股严肃基本面与定量投研的原生桌面终端。以纯粹黑底最大化 K 线与数字锐度，并根据当前标的所属市场自动联动强调色与涨跌习惯（美股翡翠绿 + 绿涨红跌，港股/A股绯红 + 红涨绿跌），同时保持系统健康状态色恒定不反转。

## Liveliness Dials

- **ENERGY**: `2 / 5`（高对比纯黑底板 + 克制绯红强调色，拒绝炫技渐变与光晕）
- **RHYTHM**: `2 / 5`（贴边满铺 K 线主画布、紧致表格行、非均质估值决策区与证据侧栏）
- **MOTION**: `1 / 5`（仅保留侧边栏展开/收起过渡与按压反馈；禁止无限呼吸脉冲、禁止卡片浮现动画）

## Identity Motif（身份母题）

1. **等宽无位移选中态（Layout-Stable Selection）**：自选股激活行、研究产物、证据审计项及设置导航与主题卡片均采用等宽背景着色（`accent_bg`）与恒定 1px 焦点边框（`border_focus`）表达选中态，禁止在选中项左侧动态插入竖线改变内部宽度；主推荐卡与主 Tab 底线等静态标尺线随当前标的所属市场在翡翠绿（美股）与绯红（港股/A股）之间自动切换。
2. **等宽数字右对齐排版（Tabular Numeric Alignment）**：所有价格、涨跌幅、财务指标、估值倍数、Token 计数与日期刻度统一使用宿主机已探测的安全等宽字体，数值严格右对齐，并按标的实际报告币种与市场区域自动渲染 `$` / `HK$` / `¥`。
3. **贴边纯黑网格与实心价签（Flush Pitch-Black Canvas）**：自选股列表与 K 线主区采用 1px 细线贴边网格，去除多余圆角套娃，右侧价格轴焦点使用高对比实心填充标尺块。全应用仅工作区浮动弹层（内核状态、视图布局）使用 `shadow_lg` 海拔投影。

## Market-Adaptive Accent & Semantic Convention（市场自适应主题引擎）

主题颜色解耦为 **底板模式（Pitch Black `#000000` / Editorial Light `#F7F7F5`）** × **市场强调色（Emerald / Crimson）**：

- **美股（`MarketRegion::Us`）**：启用翡翠绿强调色（暗色 `#00C875` / 浅色 `#0E6B40`），主图、估值灵敏度矩阵与顶栏沿用国际惯例 **绿涨红跌**。
- **港股（`MarketRegion::Hk`）与 A 股（`MarketRegion::Cn`）**：启用绯红强调色（暗色 `#D91E3A` / 浅色 `#BE123C`），主图、估值灵敏度矩阵与顶栏沿用本地惯例 **红涨绿跌**。
- **多市场混合列表独立着色**：自选股侧栏与同业对标表支持通过 `market_gain_color(region)` / `market_loss_color(region)` 按行所属市场独立判断涨跌颜色。
- **系统状态色恒定正交**：`status_ok()`（绿）与 `status_err()`（红）仅表达数据源在线、工具成功与错误警报等系统状态，绝不随 A 股/港股红涨规则反转。
- **全组合对比度门禁**：`theme::tests::all_theme_contrast_pairs_meet_wcag_aa` 自动校对 `2 种底板 × 2 套市场强调色` 共 4 组主题的全部文字、按钮填充与焦点边框对比度均满足 WCAG AA。

## Dual-Theme Color Palette（纯黑中性系 + 绯红强调色 + 正交语义色）

### 1. Pitch Black（纯黑高对比 + 绯红主题）

| Token | Hex | 用途 |
|---|---|---|
| `bg_root` | `#000000` | 主画布与 K 线纯黑底板 |
| `bg_sidebar` | `#070708` | 顶栏、左右侧栏、状态栏、图表坐标轴槽 |
| `bg_surface` | `#0D0D0F` | 卡片、表格奇数行、输入容器表面 |
| `bg_elevated` | `#151518` | 表头、浮层卡片、次级按钮表面 |
| `bg_active_tab` | `#1B1B1F` | 激活导航行与激活选项卡背景 |
| `bg_hover` | `#222227` | 悬停反馈背景 |
| `border_subtle` | `#202026` | 常规 1px 细分割线与容器边框 |
| `border_strong` | `#484852` | 强调边框与表格表头底线 |
| `border_focus` | `#E62E4D` | 焦点环与激活边框（≥ 3:1 非文本对比度） |
| `text_primary` | `#FFFFFF` | 纯白主标题、关键数字与正文 |
| `text_secondary` | `#C8C8CE` | 次级说明与辅助文本 |
| `text_muted` | `#9898A0` | 提示语与次要元数据（全背景 ≥ 5.5:1） |
| `accent_primary` | `#D91E3A` | 品牌绯红强调色，用于主 CTA 与 2px 标尺线 |
| `accent_hover` | `#EC2B47` | 主 CTA 悬停态 |
| `accent_active` | `#B8162F` | 主 CTA 按下态 |
| `accent_text` | `#FF6B81` | 高对比文字形式绯红强调色 |
| `accent_on_fill` | `#FFFFFF` | 绯红主 CTA 填充上的纯白文字（5.00:1） |
| `gain_*` / `loss_*` | 动态映射 | 随当前标的市场自适应的涨跌前景色/背景/实心填充（配合 `▲` / `▼` 使用） |
| `status_ok` / `status_err` | 固定语义色 | 系统健康/在线状态（绿）与异常/失败警报（红），不随红涨规则反转 |
| `ma_sma5` | `#F5A623` | SMA5 暖金均线（与红绿蜡烛色相正交） |
| `ma_sma20` | `#4DA6FF` | SMA20 亮蓝均线（与红绿蜡烛色相正交） |

### 2. Editorial Light（浅色研报阅读模式）

| Token | Hex | 用途 |
|---|---|---|
| `bg_root` | `#F7F7F5` | 暖白主画布 |
| `bg_sidebar` | `#EFEFED` | 顶栏、侧栏与坐标轴槽 |
| `bg_surface` | `#FFFFFF` | 内容卡片与主文档表面 |
| `bg_elevated` | `#F2F2EF` | 表头与次级按钮表面 |
| `bg_active_tab` | `#E6E6E2` | 激活导航行背景 |
| `bg_hover` | `#DFDFDA` | 悬停反馈背景 |
| `border_subtle` | `#D4D4D8` | 常规分割线 |
| `border_strong` | `#71717A` | 强调边框与表头底线 |
| `border_focus` | `#BE123C` | 焦点环与激活边框 |
| `text_primary` | `#0F0F12` | 墨黑主正文与数字 |
| `text_secondary` | `#3F3F46` | 次级标签与说明 |
| `text_muted` | `#52525B` | 辅助元数据（全背景 ≥ 5.7:1） |
| `accent_primary` | `#BE123C` | 深绯红强调色（主 CTA 与标尺线） |
| `accent_hover` | `#D11945` | 主 CTA 悬停态 |
| `accent_active` | `#9F1239` | 主 CTA 按下态 |
| `accent_text` | `#A30F33` | 文字强调色 |
| `accent_on_fill` | `#FFFFFF` | 深绯红主 CTA 上的纯白文字（6.29:1） |
| `gain_*` / `loss_*` | 动态映射 | 随当前标的市场自适应的涨跌前景色/背景/实心填充（配合 `▲` / `▼` 使用） |
| `status_ok` / `status_err` | 固定语义色 | 系统健康/在线状态（绿）与异常/失败警报（红），不随红涨规则反转 |
| `ma_sma5` | `#B45309` | SMA5 暖棕均线 |
| `ma_sma20` | `#1D5FA8` | SMA20 深蓝均线 |

## Hard Gates & Craftsmanship Rules

- **R-02 文案清洁**：UI 文案禁止使用 em dash（`—`），改用冒号、逗号或括号；禁止空洞 AI 宣传语。
- **R-04 图标克制**：禁用 `Sparkles`、`Zap`、`Bot` 等泛化 AI 装饰图标；改用金融/工具语义图标。
- **R-19 零无限循环动画**：移除全站 `pulsing_dot` 与 `fade_slide_in`，运行中状态统一使用 GPUI `Spinner`。
- **R-25 / C-4 对比度与状态完备**：双主题全部文字 ≥ 4.5:1、焦点边框 ≥ 3.0:1（由 `theme::tests::all_theme_contrast_pairs_meet_wcag_aa` 自动门禁）；行情、财报、DCF 估值与同业对比视图均具备完整的 Loading / Empty / Error 三态及重试操作；涨跌信号同时使用颜色与几何符号（`▲`/`▼`）。
- **R-32 / R-39 交互可达性**：可点击元素具备 hover/active 反馈与 `cursor_pointer`，禁用态使用 `cursor_not_allowed`；浮动弹层支持 `Escape` 键关闭。
