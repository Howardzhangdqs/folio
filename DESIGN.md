# Folio UI Design Specification

> **Design Read**: Market-Adaptive Financial Research Desk — 一个面向美股/港股/A股严肃基本面与定量投研的原生桌面终端。以纯粹黑底最大化 K 线与数字锐度，并根据当前标的所属市场自动联动强调色与涨跌习惯（美股翡翠绿 + 绿涨红跌，港股/A股绯红 + 红涨绿跌），同时保持系统健康状态色恒定不反转。

## Liveliness Dials

- **ENERGY**: `2 / 5`（高对比纯黑底板 + 克制市场强调色，拒绝炫技渐变与光晕）
- **RHYTHM**: `2 / 5`（贴边满铺 K 线主画布、紧致表格行、非均质估值决策区与证据侧栏）
- **MOTION**: `2 / 5`（统一 `120ms-200ms` `ease_out_cubic` 单次离散过渡，自动尊重系统 `reduce_motion`；禁止无限呼吸脉冲、禁止高频交互路径动画）

## Identity Motif（身份母题）

1. **等宽无位移选中态（Layout-Stable Selection）**：自选股激活行、研究产物、证据审计项及设置导航与主题卡片均采用等宽背景着色（`accent_bg`）与恒定 1px 焦点边框（`border_focus`）表达选中态，禁止在选中项左侧动态插入竖线改变内部宽度；主推荐卡与主 Tab 底线等静态标尺线随当前标的所属市场在翡翠绿（美股）与绯红（港股/A股）之间自动切换。
2. **等宽数字右对齐排版（Tabular Numeric Alignment）**：所有价格、涨跌幅、财务指标、估值倍数、Token 计数与日期刻度统一使用宿主机已探测的安全等宽字体，数值严格右对齐，并按标的实际报告币种与市场区域自动渲染 `$` / `HK$` / `¥`。
3. **贴边纯黑网格与实心价签（Flush Pitch-Black Canvas）**：自选股列表与 K 线主区采用 1px 细线贴边网格，去除多余圆角套娃，右侧价格轴焦点使用高对比实心填充标尺块。全应用仅工作区浮动弹层（内核状态、视图布局）使用 `shadow_lg` 海拔投影。

## Market-Adaptive Accent & Semantic Convention（市场自适应主题引擎）

主题颜色解耦为 **底板模式（Pitch Black `#000000` / Editorial Light `#F7F7F5`）** × **市场强调色（Emerald / Crimson）**：

- **美股（`MarketRegion::Us`）**：启用翡翠绿强调色（暗色 `#00C875` / 浅色 `#0E6B40`），主图、估值灵敏度矩阵与顶栏沿用国际惯例 **绿涨红跌**。
- **港股（`MarketRegion::Hk`）与 A 股（`MarketRegion::Cn`）**：启用绯红强调色（暗色 `#D91E3A` / 浅色 `#BE123C`），主图、估值灵敏度矩阵与顶栏沿用本地惯例 **红涨绿跌**。
- **多市场混合列表独立着色**：自选股侧栏与同业对标表支持通过 `market_gain_color(region)` / `market_loss_color(region)` 按行所属市场独立判断涨跌颜色。
- **Agent 模式专属国金证券主题蓝（`DARK_SINOLINK_ACCENT` / `LIGHT_SINOLINK_ACCENT`）**：进入 Agent 工作区模式时通过 `theme::set_agent_view_accent(true, cx)` 切换为专属主题蓝，用于明确区分「深度研究 Agent 工作台」与「市场行情终端」上下文；退出 Agent 模式时自动恢复当前标的所属市场自适应强调色。具体色值如下：

| Token | Pitch Black（`DARK_SINOLINK_ACCENT`） | Editorial Light（`LIGHT_SINOLINK_ACCENT`） |
|---|---|---|
| `primary` | `#0073BC` | `#0073BC` |
| `hover` | `#007BC7` | `#0062A3` |
| `active` | `#005C99` | `#005187` |
| `text` | `#36C2FF` | `#005087` |
| `on_fill` | `#FFFFFF` | `#FFFFFF` |
| `border_focus` | `#00AEEF` | `#0073BC` |

- **系统状态色恒定正交**：`status_ok()`（绿）与 `status_err()`（红）仅表达数据源在线、工具成功与错误警报等系统状态，绝不随 A 股/港股红涨规则反转。
- **全组合对比度门禁**：`theme::tests::all_theme_contrast_pairs_meet_wcag_aa` 自动校对 `2 种底板 × 3 套强调色（Emerald / Crimson / Sinolink）` 共 6 组主题的全部文字、按钮填充与焦点边框对比度均满足 WCAG AA。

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

## Concentric Radii & Border Specification（同心圆角与边框规范）

> **GPUI 渲染约束**：GPUI 的 `ContentMask` 仅保存矩形 `Bounds<Pixels>`，因此 **`overflow_hidden()` 不会按圆角蒙版裁切子元素**。在外层 `rounded_xl().border_1().overflow_hidden()` 内放置无圆角 + `border_1()` 或满幅不透明背景的子卡，会导致直角边框刺穿外层圆角（如历史「已保存供应方」列表缺陷）。

### 1. 圆角容器内列表子项的两种合规方案

1. **独立圆角间距布局（推荐）**：外层卡片使用 `rounded_xl().border_1()` 与内边距（`p_1()` / `p_2()`、`gap_1()` / `gap_1p5()`），**移除无意义的 `overflow_hidden()`**；每个列表子项自身使用同心圆角 `rounded_lg()`（遵循 `R_inner = max(0, R_outer - padding)`），选中态直接使用等宽背景 + `border_1().border_color(border_focus())`。
2. **贴边分组列表显式圆角匹配**：当设计确需无间距贴边列表（行间仅 `border_b_1()` 分隔）时，仅对首项施加顶部圆角、尾项施加底部圆角（直接复用 `theme::apply_grouped_row_radius(el, is_first, is_last, theme::RADIUS_CARD_PX)` 或对应 `rounded_tl`/`rounded_tr`/`rounded_bl`/`rounded_br`）。**严禁**内层选中框的直角 `border_1()` 或满幅不透明背景刺穿外层圆角。

### 2. 圆角层级语义表

| 常量（`theme.rs`） | 数值 | GPUI 方法 | 适用元素 |
|---|---|---|---|
| `RADIUS_CARD_PX` | `12px` | `rounded_xl()` | 卡片、浮层弹框、设置区块、抽屉面板容器 |
| `RADIUS_ROW_PX` | `8px` | `rounded_lg()` | 卡片内部列表行、会话历史行、导航选项 |
| `RADIUS_CONTROL_PX` | `8px` | `rounded_lg()` | 按钮、输入框、分段切换器 |
| `RADIUS_CHIP_PX` | `6px` | `rounded_md()` | 小型徽标、状态标签、键盘快捷键提示 |
| N/A | 全圆 | `rounded_full()` | **仅限单行胶囊、徽章、头像、状态圆点、极短开关** |

- **严禁误用 `rounded_full()`**：多行卡片、宽列表行、说明面板、含多行文本的选项行禁止使用 `rounded_full()`，避免产生畸形大药丸轮廓。
- **避免三层以上边框套娃**：同一视觉层级优先通过底色阶梯（`bg_root` -> `bg_surface` -> `bg_elevated`）与留白区分，仅在真正需要独立边界的容器上使用 1px 描边。
- **避免宽度溢出反模式**：禁止同一元素同时使用 `w_full()` 与 `ml_*()` / `mr_*()` / `mx_*()`；需要内缩时改为父容器 `pl_*()` / `pr_*()` / `px_*()` 或自身 `flex_1().min_w_0()`。

## Motion System & Decision Matrix（科学动效决策矩阵）

### 1. 基础设施与无障碍规范

- **统一源自 `theme.rs`**：全应用动画统一调用 `theme.rs` 导出的 8 个单次过渡原语，使用 `ease_out_cubic` 缓动曲线，时长控制在 `120ms-200ms`（硬上限 `300ms`），禁止在业务视图中零散硬编码无限动画或超长过渡。
- **系统级 `reduce_motion` 自动尊重**：应用启动时 `gpui_kit::init(cx)` 调用 `gpui_base::reduce_motion::init(cx)`，自动同步操作系统减少动态效果偏好（macOS `accessibilityDisplayShouldReduceMotion`、Windows `SPI_GETCLIENTAREAANIMATION`、Linux XDG Portal `org.freedesktop.appearance` `reduced-motion`）。底层 `EffectTransition::apply` 经 `AnimationExt::with_animation` 执行，当 `cx.reduce_motion()` 为 `true` 时自动跳过插值直接落到终态（`delta = 1.0`，零额外帧）；应用层如需显式覆盖偏好，可调用 `gpui_kit::base::set_reduce_motion_preference`。
- **零矩形裁切破坏圆角**：除 `sidebar_transition`（用于贴边无圆角的侧栏宽度折叠）外，其余 7 个动效原语均**不**添加 `overflow_hidden()`。

### 2. 动效原语目录（`crates/desktop/src/theme.rs`）

| 函数签名 | 时长 | 动效 | 容器契约 | 典型场景 |
|---|---|---|---|---|
| `sidebar_transition(id, is_open, anim_seq, full_width_px, child)` | `200ms` / `180ms` | 宽度 + 淡入淡出 | `h_full().overflow_hidden().flex_shrink_0()` | 贴边直边左右侧栏展开/收起 |
| `mode_switch_transition(id, anim_seq, child)` | `180ms` | `slide_y(4px)` + 淡入 | `size_full().min_h_0().min_w_0().flex().flex_col()` | 顶层工作区模式切换 |
| `stage_switch_transition(id, child)` | `160ms` | `slide_x(8px)` + 淡入 | `size_full().min_h_0().min_w_0().flex().flex_col()` | Agent Stage 步骤切换 |
| `side_drawer_transition(id, from_x_px, child)` | `160ms` | `slide_x(from_x_px)` + 淡入 | `h_full().min_h_0().min_w_0().flex().flex_col()` | 右侧详情抽屉、图表侧轨 |
| `panel_reveal_transition(id, from_y_px, duration_ms, child)` | `<= 300ms` | `slide_y(from_y_px)` + 淡入 | `w_full().min_w_0()` | 历史抽屉、Todo 清单、思考/工具组展开 |
| `section_reveal_transition(id, child)` | `150ms` | `slide_y(-4px)` + 淡入 | `w_full().min_w_0()` | 内容块展开、AI 解释面板、测试报告出现 |
| `tab_switch_transition(id, child)` | `140ms` | `slide_y(4px)` + 淡入 | `size_full().min_h_0().min_w_0().flex().flex_col()` | 设置分类、行情/财报/估值 Tab、研报/JSON 模式切换、左侧栏分段切换 |
| `popover_reveal_transition(id, from_y_px, child)` | `120ms` | `slide_y(from_y_px)` + 淡入 | `relative()` | 浮动菜单、模型选择、布局/内核浮层 |

### 3. 科学动效决策矩阵（该加 vs 绝不该加）

| 决策 | 组件 / 交互 | 理由 |
|---|---|---|
| **应该加** | 工作区模式切换（行情终端 <-> Agent） | 帮助用户建立空间上下文切换预期 |
| **应该加** | Tab / 分段切换（设置分类、财报三表、研报子 Tab、JSON 表格/树形/原始、左侧自选/产物） | 提供清晰的状态确认，同时保持 `size_full()` 不破坏 `uniform_list` 高度 |
| **应该加** | 侧栏、抽屉、图表侧轨开合 | 表达滑入/收起的物理来源方向 |
| **应该加** | 浮层与下拉菜单弹出 | 柔和锚定出现位置，避免生硬闪烁 |
| **应该加** | 折叠区展开（思考段、工具组、Todo、历史抽屉）与结果出现（连接测试报告、AI 解释面板、审批条、错误重试卡） | 引导视线落到新出现的离散内容 |
| **应该加** | Stage 步骤切换（按 `active_step.id` 或 `"idle"` 作 key） | 区分步骤推进，避免整块无反馈跳变 |
| **绝不能加** | K 线十字光标跟踪、滚轮缩放、平移拖拽 | 高频指针交互要求零延迟 1:1 跟手 |
| **绝不能加** | 侧栏/分屏拖拽分隔条调宽（`sidebar_resize_drag`） | 任何插值延迟都会导致明显的粘滞与抖动 |
| **绝不能加** | 流式 `TextDelta` / `ReasoningDelta` 单 token 刷新 | 高频重绘会引发闪烁与无谓掉帧；同一 `Thinking`/`Synthesis` 步骤内严禁重播入场动画 |
| **绝不能加** | 虚拟化表格行（`uniform_list`）、单元格拖拽选区、大量敏感性矩阵单元格 | 破坏虚拟化吞吐并引起滚动残影 |
| **绝不能加** | 高频重绘行情数字与报价跳动、列表大量行逐行 stagger 入场 | 干扰严肃投研阅读与数字比对 |
| **绝不能加** | 无限呼吸脉冲/背景闪烁（`pulse`/`breathe`/循环渐变） | 违反克制原则与 R-19 硬门禁；运行态仅使用 GPUI `Spinner` |

## Hard Gates & Craftsmanship Rules

- **R-02 文案清洁**：UI 文案禁止使用 em dash（`—`），改用冒号、逗号或括号；禁止空洞 AI 宣传语。
- **R-04 图标克制**：禁用 `Sparkles`、`Zap`、`Bot` 等泛化 AI 装饰图标；改用金融/工具语义图标。
- **R-19 零无限循环动画与克制动效**：全站严禁 `pulsing_dot`、无限循环呼吸动画与高频路径插值；运行中状态统一使用 GPUI `Spinner`；离散切换动画统一使用 `theme.rs` 单次过渡原语（`120ms-200ms`，上限 `300ms`），并自动尊重系统 `reduce_motion` 偏好。
- **R-25 / C-4 对比度与状态完备**：双底板 × 三套强调色全部文字 ≥ 4.5:1、焦点边框 ≥ 3.0:1（由 `theme::tests::all_theme_contrast_pairs_meet_wcag_aa` 自动门禁）；行情、财报、DCF 估值与同业对比视图均具备完整的 Loading / Empty / Error 三态及重试操作；涨跌信号同时使用颜色与几何符号（`▲`/`▼`）。
- **R-32 / R-39 交互可达性**：可点击元素具备 hover/active 反馈与 `cursor_pointer`，禁用态使用 `cursor_not_allowed`；浮动弹层支持 `Escape` 键关闭。
