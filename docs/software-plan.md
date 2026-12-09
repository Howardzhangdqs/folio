# Folio — Agent-Native 股票投研桌面工作站软件研发计划

> 本研发计划基于 [`conversation-archive.md`](./conversation-archive.md) 整理收敛后的最终工程基线制定。第一版（MVP）聚焦 **纯 Rust 原生桌面端 + GPUI Kit + BYOK（用户自带模型与 FMP API Key）+ 本地研究工作区**；Phase 4 预留多数据源、分析型数据库、MCP/ACP 开放协议与独立量化 Worker 的演进路径。

---

## 一、产品愿景、定位与范围定义

### 1.1 产品定位与核心壁垒
- **产品定义**：**Local-first、BYOK 的 Agent-Native 金融投研 IDE**（`Zed + OpenBB + Dexter + Rust Agent Harness`）。
- **范式跃迁**：区别于传统终端的 *Data-first*（Bloomberg/Wind：人找数据）和一般 AI 助手的 *Chat-first*（人问 AI），本产品定位为 ***Agent-first***——Agent 主动理解、访问、计算、操作与验证金融信息，并生成持久化、可重新编辑与重计算的 Artifact（表格、图表、估值模型、研报）。
- **核心竞争壁垒**：不在于模型本身或单张 K 线图，而在于自研的 **Finance Harness**（金融数据访问、确定性计算、研究工作区操作、工具调用安全边界与全链路证据溯源机制）。

### 1.2 MVP 12 项设计原则与 Non-Goals

| 维度 | MVP 基线原则 | 明确不做（Non-Goals） |
|---|---|---|
| 应用形式 | 纯 Rust 2024 原生桌面应用（GPUI Kit） | 跨语言混合架构（Node.js / Python / QuickJS / JS Shell） |
| 服务模式 | 本地优先、零云端服务器、客户端直连 API | 中心化后端、模型/行情中转服务器 |
| 密钥模式 | **BYOK**（模型 API Key + FMP API Key 分离） | 内置代付额度、代购买并分发数据 |
| 数据源 | **FMP Stable API** 唯一数据源（预留 Trait 边界） | 首版接入 Longbridge / Tushare / AKShare / EDGAR |
| Agent 内核 | **Rig**（去 `cli`）+ 自研 Finance Harness | 多 Agent 辩论群聊、Pi、完整 Goose、Codex Fork |
| 数据与检索 | SQLite（SQLx）+ 内存/简单缓存 | 首版引入 DuckDB / Polars / Arrow / Parquet / Tantivy / LanceDB |
| 对外协议 | 内置直调强类型工具 | 首版部署 MCP Server（`rmcp`）或 ACP Adapter |
| 业务边界 | 深度研究、数据展示、估值与报告辅助 | 自动实盘下单、完整量化回测平台、本地大模型推理引擎 |

---

## 二、总体系统架构设计

### 2.1 分层架构图

```mermaid
flowchart TD
    subgraph UI["Desktop 层 (GPUI Kit)"]
        WS["Workspace / Dock / Tabs"]
        CH["Native Charts / Financials"]
        AP["Streaming Agent Panel"]
        SET["Settings (BYOK)"]
    end

    SVC["Application Services (Typed Commands · Queries · Domain Events)"]

    subgraph AG["Agent 层 (Zero GPUI Dependency)"]
        AB["AgentBackend Trait (RigBackend)"]
        HR["Finance Harness (Session · Context · Budget · Permissions)"]
        SK["Skills Loader (SKILL.md)"]
        TR["Unified Tool Registry (18 Typed Tools)"]
    end

    subgraph FN["Finance 层"]
        FP["FinancialDataProvider Trait (FmpProvider)"]
        DM["Domain Models & Accuracy (Decimal/f64)"]
        CAL["Deterministic Calc (DCF · Growth · Indicators)"]
        EV["Artifact & Evidence Store"]
    end

    subgraph INF["Infrastructure 层"]
        TK["Single Tokio Runtime (mpsc · oneshot · CancellationToken)"]
        REQ["Reqwest (rustls · http2) + Shared FMP Scheduler"]
        SQL["SQLx + SQLite (WAL · busy_timeout)"]
        SEC["Keyring + Secrecy (OS Credential Store)"]
        LOG["Tracing (脱敏日志)"]
    end

    EXT_LLM["LLM Providers (BYOK Direct HTTPS)"]
    EXT_FMP["FMP Stable API (BYOK Direct HTTPS)"]

    UI <--> SVC
    SVC <--> AG
    SVC <--> FN
    AG <--> TR
    TR --> FN
    AG --> INF
    FN --> INF
    INF --> EXT_LLM
    INF --> EXT_FMP
```

### 2.2 五大架构铁律
1. **人机共用底层业务服务**：人类通过 UI 操作软件（如在 K 线添加均线、新建股票对比表），Agent 通过强类型 Tool 调用完全相同的 `Finance Services` 与 `Workspace` 命令，严禁模拟鼠标点击。
2. **`agent-core` 与 GPUI 零耦合**：`agent` crate 内禁止出现 `gpui::Context`、`gpui::Window`、`gpui::Entity`，确保内核可在无头 CLI 或单元测试中独立运行。
3. **单 Tokio Runtime 事件流解耦**：GPUI 独占 UI 主线程负责渲染与交互；后台仅初始化一个全局 Tokio Runtime 处理网络、数据库与 Agent；禁止在 UI 线程调用 `block_on()` 或为每个窗口/请求新建 Runtime。
4. **“数据引用”而非“全量塞入上下文”**：大体积行情或财报数据落本地存储并生成 `dataset_id` / `artifact_id` 摘要返回给模型，后续通过查询/绘图工具按引用消费。
5. **全链路可审计证据链**：研报与表格中的每个关键数字都绑定 `source`、`endpoint`、`fiscal_year`/`period`、`retrieved_at` 及计算公式，用户可点击溯源，区分实时价格、历史财报、模型估算与用户假设。

---

## 三、最终技术栈与依赖治理规范

### 3.1 MVP 锁定 `Cargo.toml` 基线

```toml
[workspace]
resolver = "3"
members = ["crates/*"]

[workspace.package]
edition = "2024"

[workspace.dependencies]
# Native desktop UI
gpui-kit = "=0.12.0"

# Agent runtime (关闭默认 cli feature)
rig = { version = "=0.47.2", default-features = false, features = [
    "reqwest",
    "agent",
    "derive",
    "rustls"
] }

# Async runtime
tokio = { version = "1", features = [
    "rt-multi-thread",
    "macros",
    "sync",
    "time",
    "net"
] }
tokio-util = { version = "0.7", features = ["rt"] }
futures-util = "0.3"

# FMP HTTP client
reqwest = { version = "0.13", default-features = false, features = [
    "json",
    "rustls",
    "http2"
] }

# Serialization & JSON Schema
serde = { version = "1", features = ["derive"] }
serde_json = { version = "1", features = ["arbitrary_precision"] }
schemars = "1"

# Application database
sqlx = { version = "=0.9.1", default-features = false, features = [
    "sqlite",
    "runtime-tokio",
    "migrate",
    "macros"
] }

# Financial domain
rust_decimal = { version = "1.43", features = [
    "serde",
    "serde-with-arbitrary-precision"
] }
chrono = { version = "0.4", features = ["serde"] }
uuid = { version = "1", features = ["v4", "serde"] }

# Credential management
keyring = "=4.2.0"
secrecy = "0.10"

# Error handling & Logging
thiserror = "2"
anyhow = "1"
tracing = "0.1"
tracing-subscriber = { version = "0.3", features = ["fmt", "env-filter"] }
```

### 3.2 关键依赖约束与跨平台构建矩阵

- **禁止重复 GPUI 实例**：仅声明 `gpui-kit = "=0.12.0"`（锁定 `gpui-pre 0.3.15`），**严禁**再直接引入 `gpui`、`gpui-pre`、`gpui-component`、`gpui-base`、`gpui-fast`、`gpui-shell` 或 Zed Git main 分支。
- **禁止 SQLite 链接冲突**：依赖图中只允许存在一个 `libsqlite3-sys` 版本，严禁混用 `rusqlite` 或自带独立 SQLite 引擎的 Agent 框架。
- **TLS 与 Feature 纪律**：统一使用 `rustls`；禁止使用 `features = ["full"]`、Git `main` 分支依赖及 `nightly-only` 业务代码；不同时引入两个 Agent 框架。
- **跨平台编译工具链要求**：

| 目标平台 | 构建环境前置要求 |
|---|---|
| macOS | macOS 15+、Xcode Command Line Tools |
| Windows | Windows 10+、VS 2022 C++ Build Tools、MSVC、CMake |
| Linux | Clang、GCC、Wayland/X11 开发库、系统字体与 Secret Service 依赖 |

### 3.3 全生命周期依赖演进矩阵（覆盖全部 23 项取舍）

| 阶段 | 引入 / 保留项 | 延后 / 排除项 |
|---|---|---|
| **MVP (Phase 1–3)** | `gpui-kit`、`rig`、`tokio`、`tokio-util`、`futures-util`、`reqwest`、`serde`/`serde_json`、`schemars`、`sqlx`(SQLite)、`rust_decimal`、`chrono`、`uuid`、`keyring`、`secrecy`、`thiserror`、`anyhow`、`tracing`；按需评估 `chrono-tz`、`pulldown-cmark` | **延后**：`DuckDB`、`Polars`、`Arrow`、`Parquet`、`Tantivy`、`LanceDB`、`rmcp`、`ACP`、`OpenTelemetry`、`Moka`、`nalgebra`、`ndarray` |
| **Phase 4（平台化）** | 按需引入 `rmcp`（3.12.1 可选 feature）、`DuckDB`（受限沙箱 SQL）、`Tantivy`（配中文分词）→ `LanceDB`、`Polars`/`Arrow`/`Parquet`、`agent-client-protocol`、独立沙箱 `Python Worker`、`OpenTelemetry` | **永久排除**：`Pi`（Node.js）、`Goose`（整包）、`Everruns`（功能重叠）、`genai`（若 Rig 稳定则不换；仅作替代预案）、`PyO3`（主进程嵌入）、`QuickJS`/`gpui-shell`、`LangGraph` |

---

## 四、仓库布局与 Crate 演进规划

### 4.1 MVP 阶段 5 Crate 精简工作区

```text
folio/
├── Cargo.toml
├── Cargo.lock
├── rust-toolchain.toml          # 在 Phase 0 确定 MSRV 后锁定（参考 Rig 1.95.0 与 GPUI 要求）
├── deny.toml                    # cargo-deny 许可证与安全审计策略
├── crates/
│   ├── desktop/                 # GPUI Workspace、Dock、图表、设置页、Streaming Agent Panel
│   │   └── src/{main.rs, workspace/, settings/, charts/, agent_panel/}
│   ├── agent/                   # AgentBackend、RigBackend、AgentLoop、Session、Events、Context、Skills、Tools
│   │   └── src/{runtime.rs, models.rs, session.rs, events.rs, context.rs, tools/}
│   ├── finance/                 # FinancialDataProvider、FmpProvider、领域模型、DCF/成长率/技术指标计算
│   │   └── src/{provider.rs, fmp/{client.rs, endpoints.rs, dto.rs, error.rs}, models/, valuation/, indicators/}
│   ├── storage/                 # SQLx SQLite 连接池(WAL)、Migrations、Artifact/Session/Watchlist DAO
│   │   └── {migrations/, src/}
│   └── credentials/             # Keyring + Secrecy 跨平台凭据读写与内存保护封装
│       └── src/
├── skills/                      # 内置投研方法 SKILL.md 模板
├── assets/                      # 字体、图标、主题资源
├── tests/                       # 模拟金融数据集与端到端回归测试
└── .github/workflows/           # 三平台构建与安全门禁 CI
```

### 4.2 远期 Monorepo 拆分路径（Phase 4 触发）
当出现 **① 独立 Headless CLI 交付、② 对外提供 MCP Server、③ 多数据源（Longbridge/EDGAR/Tushare）并行开发、④ 独立 Python 量化 Worker** 需求时，再按 `alpha-terminal/` 目标架构拆分为 `apps/{desktop, cli, mcp-server}`、细粒度 `crates/*`（`ui`, `workspace`, `charting`, `agent-{core,session,tools,skills,providers,acp}`, `finance-core`, `provider-*`, `search`, `artifacts`, `telemetry`）与 `workers/python/`。

---

## 五、核心模块详细设计与接口契约

### 5.1 Desktop & Workspace 模块（`crates/desktop`）
1. **Zed 风格多栏研究工作区**：
   - **活动栏 + 左侧导航**：`WATCHLIST`（自选股与涨跌幅）+ `RESEARCH`（按股票/专题分组的研究文档、估值模型、对比表树形目录）。
   - **中央多 Pane/Tab 主区**：支持自由分屏组合 **10 类工作区对象**——股票列表、原生 K 线图（GPUI Path 绘制、成交量、均线与指标叠加）、财务报表数据表格、投资逻辑 Markdown 文档、选股策略、命令面板、估值模型、研究证据面板、回测/验证视图。
   - **右侧流式 Agent Panel**：展示动态 `ResearchPlan` 步骤状态（待执行/进行中/已完成）、Tool Calling 卡片、可点击打开的 `Artifacts` 列表，以及带 `+ Context` 的对话输入区。
   - **底部状态栏**：FMP 数据连接状态、本地工作区标识、活跃 Agent 任务数与配额/Token 监控。
2. **设置页面（BYOK 解耦设计）**：
   - 左侧 5 大分类：`General`、`AI Providers`、`Market Data`、`Agent`、`Privacy`。
   - **AI Providers 与 Market Data 彻底解耦**：用户仅配置 FMP API Key、不配置模型 Key 时，仍可完整浏览行情、K 线与财报工作区。
   - 每个模型配置项强制提供 **“测试连接”**，分别校验：① 基础文本生成；② 流式输出；③ Tool Calling 兼容性（防止非标 OpenAI Compatible 网关静默失败）。

### 5.2 Agent Harness 模块（`crates/agent`）

1. **后端隔离抽象（防 Rig API 变更绑定）**：
```rust
#[async_trait::async_trait]
pub trait AgentBackend: Send + Sync {
    async fn start(
        &self,
        request: AgentRequest,
        events: AgentEventSender,
        cancel: CancellationToken,
    ) -> Result<AgentOutcome, AgentError>;
}
```
首版实现 `RigBackend`（封装 `AgentRunner`、`AgentHook`、`stream()`/`run_channel()`、`resume()`），未来可平滑替换为基于 `genai` 的 `NativeBackend` 或其他后端。

2. **统一事件协议 `AgentEvent`**：
```rust
pub enum AgentEvent {
    RunStarted,
    PlanUpdated(ResearchPlan),
    TextDelta(String),
    ToolCallStarted(ToolCall),
    ToolCallCompleted(ToolResult),
    ArtifactCreated(Artifact),
    ApprovalRequested(Approval),
    UsageUpdated(TokenUsage),
    RunCompleted,
    RunFailed(String),
    Cancelled,
}
```
所有事件通过 Tokio Channel 推送至 GPUI，驱动对应 Entity 局部刷新；全部事件流同步写入 SQLite 用于会话回放、异常恢复、成本核算与行为审计。

3. **结构化工具输出 `ToolOutput`**：
```rust
pub struct ToolOutput {
    pub summary: String,
    pub artifact_ids: Vec<ArtifactId>,
    pub evidence: Vec<EvidenceRef>,
    pub structured_data: serde_json::Value,
}
```

4. **BYOK 模型供应分级与 Schema 适配**：
   - **P0**：OpenAI（原生 API）、Anthropic（原生 Messages API，`api_key` + `base_url` + 协议版本）。
   - **P1**：Google Gemini、DeepSeek、OpenRouter、自定义 OpenAI Compatible。
   - **P2**：Ollama（本地模型）。
   - 在模型适配层对 `schemars` 生成的 JSON Schema 做子集裁剪与规范化，确保不同厂商稳定执行 Tool Calling。

5. **Skills 系统（`skills/*/SKILL.md`）**：
   首批内置 7 个投研技能模板：`fundamental-analysis`、`technical-analysis`、`dcf-valuation`、`earnings-analysis`、`sector-research`、`portfolio-analysis`、`investment-memo`，并开放用户目录扩展自定义投研方法论。

6. **运行时护栏**：每次 Run 强制绑定 `CancellationToken`、单步/总超时、最大 Tool 调用次数、Token/费用预算上限，以及写入类/高配额消耗操作前的审批 Hook。

### 5.3 FMP 金融数据引擎模块（`crates/finance`）

1. **数据源抽象 Trait（预留多供应商扩展）**：
```rust
#[allow(async_fn_in_trait)]
pub trait FinancialDataProvider {
    async fn search(&self, query: &str) -> Result<Vec<Symbol>, DataError>;
    async fn quote(&self, symbol: &Symbol) -> Result<Quote, DataError>;
    async fn company_profile(&self, symbol: &Symbol) -> Result<CompanyProfile, DataError>;
    async fn historical_prices(&self, request: HistoricalPriceRequest) -> Result<Vec<Candle>, DataError>;
    async fn financial_statements(&self, request: StatementRequest) -> Result<FinancialStatements, DataError>;
}
```
所有数据经 `FMP Stable API → FMP DTO → Domain Models → Finance Services` 防腐层转换，禁止原始 JSON 字段穿透至 UI 与 Agent。

2. **FMP Stable API 接入清单（`https://financialmodelingprep.com/stable/`，Header 传 `apikey`）**：
   - **P0（Phase 1）**：`/search-symbol`、`/search-name`、`/profile`、`/quote`、`/historical-price-eod/full`、`/income-statement`、`/balance-sheet-statement`、`/cash-flow-statement`、`/key-metrics`、`/ratios`。
   - **P1（Phase 3）**：`/company-screener`、`/analyst-estimates`、`/news/stock`。
   - **P2（Phase 3 扩展）**：`/earning-call-transcript`、`/revenue-product-segmentation`、`/historical-chart/5min`。

3. **订阅权限探测与全局调度器**：
   - 实现 `ProviderCapabilities` 动态识别订阅档位（Basic 250 次/天、Starter 300 次/分、Premium 750 次/分、Ultimate 3,000 次/分及 30 天滚动流量限制）；遇到 401/403 未授权端点时向 UI 与 Agent 明确报告不可用，严禁编造或无限重试。
   - **全局共享单一 FMP 请求调度器**：集中控制并发、限流排队与短期去重缓存，避免多窗口或并发工具调用耗尽配额。
   - **8 类标准化错误处理**：Invalid API Key（停并提示换 Key）、Unauthorized Endpoint（提示权限不足）、Rate Limited 429（遵守退避或终止）、Network Timeout（有限重试）、Server Error 5xx（指数退避）、Empty Response（标不可用）、Invalid Response（结构化解析错）、Cancelled（即时中止）。

4. **金融数值精度规范**：
   - HTTP 反序列化使用 `serde_json` `arbitrary_precision` + `rust_decimal` `serde-with-arbitrary-precision`，妥善处理大整数与 `null` 字段。
   - 股价、持仓成本、金额使用 `Decimal`；股数/成交量使用 `i64`/`u64`（碎股用 `Decimal`）；收益率、回归与技术指标使用 `f64`；GPUI 图表渲染坐标使用 `f32`。财务计算显式携带币种、精度与舍入规则。

### 5.4 统一金融工具系统（18 个强类型 Tool）

> 安全红线：**禁止提供通用的 `call_fmp_api(url, params)` 工具**；所有工具必须强类型输入、限流受控，且输出强制携带 `source`、`endpoint`、`retrieved_at` 等溯源字段。

| 类别 | 工具名称 | 执行实现 | 类别 | 工具名称 | 执行实现 |
|---|---|---|---|---|---|
| 标的检索 | `search_stock` | FMP | 筛选资讯 | `screen_stocks` | FMP |
| 公司概况 | `get_company_profile` | FMP | 新闻资讯 | `get_stock_news` | FMP |
| 实时报价 | `get_quote` | FMP | 同业对比 | `compare_companies` | FMP + Rust |
| 历史行情 | `get_historical_prices` | FMP | 估值建模 | `calculate_dcf` | Rust 确定性计算 |
| 利润表 | `get_income_statement` | FMP | 成长指标 | `calculate_growth_rates` | Rust 确定性计算 |
| 资产负债 | `get_balance_sheet` | FMP | 技术指标 | `calculate_technical_indicators` | Rust 确定性计算 |
| 现金流 | `get_cash_flow_statement` | FMP | 工作区图表 | `create_chart` | GPUI Workspace |
| 关键指标 | `get_key_metrics` | FMP | 持久化研报 | `create_research_report` | 本地 Artifact |
| 财务比率 | `get_financial_ratios` | FMP | 自选管理 | `update_watchlist` | SQLite |

### 5.5 存储与安全模块（`crates/storage` & `crates/credentials`）
1. **SQLite（SQLx 0.9.1）**：启用 **WAL 模式**、配置合理的 `busy_timeout` 并严控单事务时长；核心表涵盖：`provider_configs`（仅存 `credential_ref`）、`watchlists`、`research_workspaces`、`sessions`、`agent_events`、`artifacts`、`evidence_refs`、`tool_audit_logs`、以及短时行情/财报缓存（需遵守 FMP 缓存条款，禁止积攒规避订阅）。
2. **凭据与隐私红线**：
   - 使用 `keyring 4.2.0` 写入系统凭据库（macOS Keychain / Windows Credential Manager / Linux Secret Service），运行时用 `secrecy::SecretString` 封装防 `Debug` 泄露。
   - **7 处严禁出现明文 Key**：`settings.json`、`config.toml`、`SQLite`、`Agent Session`、`Tool Logs`、`Research Reports`、`Git Repository`。
   - Linux 无 Secret Service 时弹窗提示用户选择仅在当前进程内存保留密钥，禁止静默退回明文文件。
   - `tracing` 层显式脱敏，禁止打印完整 HTTP Header（含 `apikey` / `Authorization`）、模型完整请求体与 FMP 原始载荷。

---

## 六、分阶段研发路线图（Phase 0 ~ Phase 4）

### Phase 0：立项前 PoC 与底座验证（第 1–2 周）
- **目标**：验证最核心的 6 个组件集成可行性，消除编译、许可证与接口风险。
- **核心任务**：
  1. 初始化 `folio/` Workspace，锁定 `gpui-kit =0.12.0` + `rig =0.47.2`（关 `cli`）+ `tokio` + `reqwest` + `sqlx =0.9.1` + `keyring =4.2.0`，确定 `rust-toolchain.toml` MSRV。
  2. 完成 macOS / Windows / Linux 三平台空窗口启动、System Keychain 读写、`libsqlite3-sys` 唯一链接与 `rustls` 检查。
  3. 构造全模拟金融数据集（Mock FMP 数据），跑通 `RigBackend` 流式输出 + Tool Calling + 5 类异常场景测试（执行中取消、断网、模型非法 JSON、429 限流、上下文超限）。
  4. 如计划公开发布或商业化，同步向 FMP 发起条款确认邮件。
- **出口门禁**：通过本文档第七节「PoC 验证清单（16 项）」及核心依赖编译检查。

### Phase 1：MVP 基础投研工作站（第 3–6 周）
- **目标**：打造不依赖大模型即可独立运行的本地金融投研工作站。
- **核心任务**：
  1. 实现 `crates/storage` SQLx Migrations、WAL 配置与自选股/工作区状态持久化。
  2. 实现 `crates/credentials` 与设置页面（AI Providers 与 Market Data 分离、FMP Key 验证与 `ProviderCapabilities` 探测）。
  3. 实现 `crates/finance` FMP Stable API P0 10 个接口、DTO→Domain 转换（`Decimal` 精度处理）及全局限流调度器。
  4. 实现 `crates/desktop` Zed 风格 Workspace/Dock/Tabs、自选股侧边栏、原生 GPUI K 线图（含缩放/十字光标/成交量）与三大财务报表表格视图。
- **出口门禁**：无 LLM Key 状态下流畅查股、看 K 线、看财报与管理自选股。

### Phase 2：BYOK Agent 内核与研究闭环（第 7–10 周）
- **目标**：打通“提问 → 规划 → 调工具查数据 → 操作工作区 → 流式生成研究结果”的 Agent-first 闭环。
- **核心任务**：
  1. 实现 `crates/agent` `AgentBackend`、`RigBackend`、`AgentEvent` 流式通道与 `schemars` 多模型裁剪适配。
  2. 完成 BYOK 模型设置（OpenAI/Anthropic P0 及连接三项自检：文本/流式/Tool Calling）。
  3. 实现第一版 18 个强类型工具注册与执行，确保工具操作与人类 UI 操作共用底层服务。
  4. 构建 GPUI 流式 Agent Panel（展示研究计划进度、工具卡片、Artifact 列表与任务取消按钮），并实现会话持久化、异常中断恢复与 Token/工具次数预算限制。
- **出口门禁**：使用模拟数据跑通完整多轮投研任务及异常中断恢复测试。

### Phase 3：深度投研能力、Skills 与可审计证据链（第 11–14 周）
- **目标**：落地金融核心壁垒——确定性计算、专业方法论与可审计产物。
- **核心任务**：
  1. 补齐 FMP P1/P2 接口（选股器、分析师预期、新闻、营收分段等）与降级提示逻辑。
  2. 实现纯 Rust 确定性计算引擎（DCF 估值、成长率、技术指标叠加、`compare_companies` 横向对比）。
  3. 实现 `skills/` 目录 `SKILL.md` 加载器与首批 7 套投研技能模板，支持用户自定义 Skill。
  4. 实现持久化、可重编辑/重计算的 `Artifact`（表格、图表、Markdown 研报）与点击可查看原始 FMP 接口/报告期/时间戳/公式的 `Evidence` 溯源面板。
- **出口门禁**：通过「MVP 开发清单（16 项）」及「依赖验收清单（19 项）」全部条目。

### Phase 4：平台化与多引擎演进（MVP 稳定后按需启动）
- **核心演进方向**：
  1. **多数据源扩展**：接入 Longbridge OpenAPI（港美股实时行情）、SEC EDGAR（原始披露）、FRED（宏观）、Tushare/AKShare（A 股）。
  2. **分析与检索升级**：按需引入 DuckDB（受限只读沙箱 SQL）+ Parquet + Arrow/Polars 处理海量时序与因子；全文检索按 SQLite FTS5 → Tantivy（中文分词）→ LanceDB（向量语义召回）渐进演进。
  3. **协议开放与外部 Agent**：启用 `rmcp`（可选 Cargo Feature）对外暴露 Finance MCP Server，按需通过 `agent-client-protocol`（ACP）接入外部 Coding/策略 Agent（如 Codex App Server）。
  4. **高阶自动化**：独立隔离的 Python 量化 Worker 进程、动态按需 Subagent、定时研究任务调度、Headless CLI 与 OpenTelemetry 追踪。

---

## 七、工程质量门禁与完整验收体系

### 7.1 开发审计工具与 CI 必跑指令
必备开发工具：`cargo-audit`、`cargo-deny`、`cargo-nextest`、`cargo-machete`、`cargo-udeps`、`clippy`、`rustfmt`。每次依赖变更或 PR 合并前强制执行：
```bash
cargo metadata --format-version 1
cargo tree --duplicates
cargo tree --edges features
cargo check --workspace --locked
cargo build --workspace --release --locked
cargo test --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo audit
cargo deny check
cargo machete
```
重点审计 5 条关键依赖链：`gpui-kit → gpui-pre`、`rig → (rig-core, rig-agent, rig-reqwest)`、`reqwest → (rustls, crypto provider)`、`sqlx → libsqlite3-sys`、`keyring → OS credential store`。

### 7.2 三大阶段验收清单（全量追踪）

#### A. PoC 内核验证清单（Phase 0，16 项）
- [ ] **基础执行**：支持 OpenAI、Claude、DeepSeek 等目标模型
- [ ] **基础执行**：支持流式文本及 Tool Calling
- [ ] **基础执行**：支持并行或受控串行的工具调用
- [ ] **基础执行**：支持任务取消和超时
- [ ] **金融适配**：能直接注册 Rust 强类型工具
- [ ] **金融适配**：能够返回 Artifact 和数据集引用
- [ ] **金融适配**：支持工具执行前权限检查
- [ ] **金融适配**：支持 Token、费用和工具次数限制
- [ ] **桌面集成**：可独立于 GPUI 运行
- [ ] **桌面集成**：事件流能够驱动 GPUI 界面
- [ ] **桌面集成**：支持会话及任务持久化
- [ ] **桌面集成**：异常退出后能够恢复或安全终止
- [ ] **工程质量**：macOS、Windows、Linux 构建验证
- [ ] **工程质量**：编译时间及二进制体积测试
- [ ] **工程质量**：依赖许可证及安全审计
- [ ] **工程质量**：模型协议兼容和错误恢复测试（含中途取消、断网、非法 JSON、限流、超上下文）

#### B. 依赖与发布验收清单（Phase 0–3，19 项）
- [ ] **依赖构建**：Cargo Workspace 依赖解析成功
- [ ] **依赖构建**：GPUI 仅使用一个匹配版本
- [ ] **依赖构建**：Rig 不引入不必要的 CLI
- [ ] **依赖构建**：TLS 后端及 SQLite sys crate 无冲突
- [ ] **依赖构建**：Cargo.lock 提交并锁定
- [ ] **跨平台验证**：macOS 原生构建及启动
- [ ] **跨平台验证**：Windows MSVC 构建及启动
- [ ] **跨平台验证**：Linux Wayland / X11 构建及启动
- [ ] **跨平台验证**：系统凭据存储读写测试
- [ ] **BYOK 与金融 API**：OpenAI / Anthropic 流式工具调用
- [ ] **BYOK 与金融 API**：FMP API Key 验证
- [ ] **BYOK 与金融 API**：FMP 订阅权限识别（`ProviderCapabilities`）
- [ ] **BYOK 与金融 API**：FMP 限流与任务取消
- [ ] **BYOK 与金融 API**：财务数值及 null 字段正确解析
- [ ] **BYOK 与金融 API**：日志和崩溃报告无密钥泄露
- [ ] **发布安全**：`cargo audit` 无未处置漏洞
- [ ] **发布安全**：`cargo deny` 许可证审核
- [ ] **发布安全**：FMP 数据展示及 AI 使用授权确认
- [ ] **发布安全**：使用模拟金融数据完成 Agent 回归测试

#### C. 产品功能里程碑清单（对应原 16 项 MVP 路线，适配 FMP 收敛版）
- [ ] **Phase 1**：GPUI Workspace 和 Dock 布局
- [ ] **Phase 1**：FMP P0 行情、自选股与原生 K 线图
- [ ] **Phase 1**：SQLite + SQLx 本地存储与 Keyring 密钥管理
- [ ] **Phase 1**：FMP Stable Data Provider 与全局调度器
- [ ] **Phase 2**：Rig 模型适配与 `AgentBackend` 抽象
- [ ] **Phase 2**：Agent Loop 与 18 个强类型 Tool Registry
- [ ] **Phase 2**：流式 Agent Panel 交互
- [ ] **Phase 2**：会话持久化、取消任务和预算控制
- [ ] **Phase 3**：FMP P1/P2 深度数据（新闻、筛选、预期、分段）
- [ ] **Phase 3**：DCF 估值、成长率、技术指标与同业比较计算
- [ ] **Phase 3**：`SKILL.md` Skills 系统
- [ ] **Phase 3**：结构化可编辑研报、图表及可点击证据链
- [ ] **Phase 4**：MCP Server 与 Client（`rmcp`）
- [ ] **Phase 4**：ACP 外部 Agent 接入
- [ ] **Phase 4**：独立安全隔离 Python Worker（及 DuckDB/Tantivy/LanceDB 按需升级）
- [ ] **Phase 4**：定时研究、动态 Subagent 与任务调度

---

## 八、源码参考与技术调研路线图

按推荐阅读顺序排列（明确“学什么”与“不照搬什么”）：

| 优先级 | 项目 | 重点吸收内容 | 明确隔离 / 不照搬内容 |
|---|---|---|---|
| **01** | [GPUI Kit](https://github.com/longbridge/gpui-kit) | 原生组件、表格、Dock、主题系统 | 不直接引 `gpui-shell` / `gpui-fast` |
| **02** | [Rig](https://github.com/0xPlaygrounds/rig) | `AgentRunner`、sans-I/O 状态机、Hooks、事件通道 | 禁用默认 `cli` feature；加 `AgentBackend` 防腐 |
| **03** | [Zed](https://github.com/zed-industries/zed) | Workspace、Pane、Entity、Action、Agent Panel 交互 | **严禁直接复制 GPL-3.0 源码进闭源商业代码** |
| **04** | [Longbridge Lite](https://github.com/longbridge/longbridge-lite) | GPUI Path K 线绘制、行情缓存、交易日与几何计算 | 不照搬 QuickJS / `gpui-shell` 混合架构 |
| **05** | [Dexter](https://github.com/virattt/dexter) | 金融研究任务规划、验证闭环与自主迭代逻辑 | 非 Rust 运行时，仅作逻辑参考 |
| **06** | [OpenBB](https://github.com/OpenBB-finance/OpenBB) | 数据标准化、Provider 能力模型、工作区上下文注入 | 不直接引入 Python 运行时 |
| **07** | [FinRobot](https://github.com/AI4Finance-Foundation/FinRobot) | 财务建模、DCF、确定性计算与 LLM 推理分离 | 仅作方法论参考 |
| **08** | [rust-genai](https://github.com/jeremychone/rust-genai) | 多模型协议抽象与推理内容保留 | 作为 Rig 的备选替代方案储备 |
| **09** | [Everruns](https://github.com/everruns/everruns) | 可持久化 Turn/Event 状态机设计 | pre-1.0 且功能重叠，暂不引入 |
| **10** | [Goose](https://github.com/aaif-goose/goose) | 工具扩展、权限控制、上下文压缩与恢复 | 不引入整包，防双会话/双权限冲突 |
| **11** | [Codex](https://github.com/openai/codex) | 任务中断恢复、权限审批与沙箱机制 | 不直接 Fork，远期通过 App Server 接入 |
| **12** | [NautilusTrader](https://github.com/nautechsystems/nautilus_trader) & [Pi](https://github.com/earendil-works/pi) | Rust 金融领域模型（Nautilus）；极简 Loop 思想（Pi） | 不引入 TS 版 Pi 或 Node.js 运行时 |

> 扩展产品灵感库：[FinceptTerminal](https://github.com/Fincept-Corporation/FinceptTerminal)、[TradingAgents](https://github.com/TauricResearch/TradingAgents)、[Qlib](https://github.com/microsoft/qlib)、[AI Hedge Fund](https://github.com/virattt/ai-hedge-fund)、[Longbridge OpenAPI](https://github.com/longbridge/openapi)、[Awesome Finance Agents](https://github.com/aowang-ai/awesome-finance-agents)。

---

## 九、合规、安全与技术风险登记册

| 风险项 | 级别 | 具体描述 | 缓解与应对措施 |
|---|---|---|---|
| **FMP AI Use Policy 与数据分发合规** | **高（发布阻断）** | 2026-11-17 生效条款限制未经许可分发、积累缓存、用于 AI 模型训练/开发与评估；BYOK 不自动免责。 | ① 开发期严格使用**模拟金融数据**做自动化测试与 Agent 回归；② 公开/商业化前书面咨询 FMP 确认客户端展示、发往 LLM、本地缓存与研报导出三项授权；③ 禁止长期海量囤积式缓存。 |
| **Zed 源码 GPL-3.0 传染风险** | **高** | Zed 主体为 GPL-3.0-or-later，而 GPUI 与 GPUI Kit 为 Apache-2.0。 | 仅阅读 Zed 架构思路，严禁直接复制粘贴 Workspace/Editor/Agent Panel 源码；CI 强制运行 `cargo deny check` 审查全依赖树许可证。 |
| **GPUI Kit & Rig pre-1.0 破坏性更新** | **中-高** | `gpui-kit 0.12.0` 与 `rig 0.47.2` 均快速迭代，API 与 Rust MSRV 可能变化。 | 在 `Cargo.toml` 中精确锁定版本（`=0.12.0`、`=0.47.2`）；Agent 侧封装 `AgentBackend` 隔离层；通过 `Cargo.lock` 锁死传递依赖。 |
| **原生链接冲突（SQLite / TLS / GPUI）** | **中-高** | `libsqlite3-sys` 多版本冲突、OpenSSL/rustls 混用、GPUI 类型双实例不兼容。 | 单一 `sqlx` 禁 `rusqlite`、统一 `rustls`、仅引入 `gpui-kit`；依赖变更必跑 `cargo tree --duplicates`。 |
| **OpenAI Compatible Tool Calling 差异** | **中** | 各三方代理/本地模型对 JSON Schema、并行工具调用和流式 Tool Call 支持不一致。 | 在 `schemars` 输出后增加供应商适配裁剪层；设置页内置“文本/流式/Tool Calling”三项连接自检；保留 `rig` 解析容错与重试提示。 |
| **FMP JSON 精度与权限差异** | **中** | 大整数、浮点数精度丢失、`null` 字段以及 Basic/Starter/Premium/Ultimate 权限差异导致 401/403/429。 | 开启 `arbitrary_precision` 直转 `Decimal`；全字段按可空设计 DTO；实现 `ProviderCapabilities` 降级与全局共享限流调度器。 |
| **BYOK API Key 泄露** | **高** | 密钥意外写入配置、数据库、会话记录、研报、崩溃日志或 URL Query。 | 统一放 HTTP Header（`apikey`）；`keyring + secrecy` 托管；`tracing` 脱敏过滤；严守 7 处禁明文落盘红线。 |

---

## 十、立项启动前的待定决策事项

在正式创建 Phase 0 Rust 工程骨架前，建议明确以下 5 项核心输入：
1. **分发与商业定位**：本项目是个人自用投研工作站，还是计划开源 / 公开发布或商业化？（决定 FMP 企业授权咨询的触发时机与合规边界）
2. **主力开发与首发平台**：优先验证 macOS、Windows 还是 Linux（Wayland/X11）？
3. **当前 FMP 订阅档位**：您目前持有的 FMP API Key 属于 Basic（免费）、Starter、Premium 还是 Ultimate？（决定 Phase 0/1 实测接口范围与限流阈值）
4. **首测 BYOK 模型供应商**：Phase 0 PoC 优先以 OpenAI、Anthropic Claude，还是 DeepSeek / OpenRouter 为第一验证对象？
5. **工程落地路径**：是否在当前项目目录 `/data/github/folio/` 下初始化 `folio` Cargo Workspace 开始 Phase 0 PoC？
