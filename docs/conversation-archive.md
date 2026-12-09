# 投研 Agent 技术栈对话完整归档

> 本文档完整整理自原始对话导出文件 [`raw-conversation.md`](./raw-conversation.md)（共 2706 行，包含 3 轮深度技术讨论），保留全部技术选型、对比数据、源码链接、Rust 代码示例、架构图、检查清单及决策演进细节。所有原始自定义导出标签（`<card>`、`<box>`、`<svg>`、`<checkbox>` 等）均已转换为标准 Markdown 表格、Mermaid 图表与任务列表。

---

## 对话演进总览

| 轮次 | 用户核心诉求 / 质疑 | 关键决策转向与收敛结果 |
|---|---|---|
| **第一轮**（L1–L812） | 制作面向 Agent 的股票投研软件，采用 **Rust + GPUI**，求推荐技术栈、参考项目与 Agent 内核。 | 确立 **Agent-Native 投研 IDE（Zed + OpenBB + Dexter + Rust Agent Harness）** 产品定位；列出完整生态技术栈（18 项）、14 个参考项目、Rig/Goose/Codex/Pi 对比、16 项第一版工具与 4 阶段 MVP 路线。 |
| **第二轮**（L815–L1654） | 质疑 `Pi` 是否适合 Rust 应用，要求认真研究每一个依赖的原生集成可行性。 | 严格区分「直接依赖 / 协议集成 / 源码参考」三类边界；**排除 TypeScript 版 Pi（及完整 Goose/Codex/QuickJS/JS Shell）作为内置内核**；聚焦 `Rig 0.47.2`、`rust-genai 0.7.7`、`Everruns`；核查 Zed GPL-3.0 许可证与 `gpui-kit 0.12` 关系；精简数据库（暂缓 Polars、LanceDB，先用 SQLite+DuckDB）并重排 12 项源码阅读优先级。 |
| **第三轮**（L1656–L2706） | 明确采用 **BYOK** 模式，第一版仅支持 **FMP（Financial Modeling Prep）** 单一数据源（用户提供 API Key），要求逐一检查所有依赖确保无冲突。 | 最终收敛为 **Local-first + BYOK 纯 Rust 原生桌面端**（`Rust 2024 + GPUI Kit 0.12.0 + Rig 0.47.2 [关 cli] + FMP Stable API 自研 Client + SQLite/SQLx 0.9.1 + Keyring 4.2.0 / Secrecy 0.10.3`）；延迟 DuckDB/Polars/Tantivy/LanceDB/rmcp/ACP/Python 等重型及非首版依赖；指出 **2026 年 11 月 17 日生效的 FMP AI Use Policy** 合规红线，并给出 `Cargo.toml` 模板与 19 项工程验收清单。 |

---

## 第一轮：初始全景技术栈与产品构想（原文件 L1–L812）

### 1.1 产品核心定位与三大范式对比

核心方向：打造一个面向金融投研的 **Agent-Native IDE（智能体原生投研工作站）**，类似于 Cursor、Zed 之于软件开发，本软件之于股票投资研究。Agent 不只是右侧的聊天助手，而是能够主动操作数据、调用分析工具、绘制图表、管理研究空间、生成研报、验证投资假设的核心执行者。整体优先考虑**本地优先（Local-first）、高性能原生 UI、可插拔 Agent 内核，以及人类和 Agent 共用的金融工具系统**。

| 范式 | 代表产品 | 核心交互特征 |
|---|---|---|
| **Data-first** | Bloomberg / Wind | 人找数据（多网格行情图表拼盘，人工翻找与整理数据） |
| **Chat-first** | 传统 AI 金融助手 | 人问 AI（单向对话问答，输出纯文本） |
| **Agent-first** | 本投研终端 | **Agent 执行研究**（Agent 直接调度 Data、Calc、Docs 等环境能力） |

项目公式定义为：**Zed + OpenBB + Dexter + Rust Agent Harness**，其真正的竞争壁垒不是模型或 K 线图本身，而是：**一套让 Agent 能够理解、访问、计算、操作、验证金融信息的完整环境**（如同 Coding Agent 需要文件系统、终端、编译器和测试工具一样，金融 Agent 需要属于自己的数据系统、金融计算引擎、研究工作区和验证机制）。

### 1.2 初始整体技术栈（18 项）

| 模块 | 首选技术 | 用途 |
|---|---|---|
| 编程语言 | Rust | 核心业务及基础设施 |
| GUI 框架 | GPUI | GPU 加速原生桌面界面 |
| UI 组件库 | gpui-component | Dock、表格、输入框、主题系统 |
| Agent 内核 | Rig + 自研 Harness | 模型调用、工具执行、任务管理 |
| Agent 工具协议 | MCP / rmcp | 对内对外暴露金融能力 |
| 外部 Agent 接入 | ACP | 接入兼容的第三方 Agent |
| 异步运行时 | Tokio | 异步任务、网络请求 |
| 应用数据库 | SQLite + SQLx | 会话、配置、自选股、研究状态 |
| 分析数据库 | DuckDB | 金融时序数据、OLAP 查询 |
| 数据计算 | Polars | 财务数据处理、因子分析 |
| 数据交换 | Apache Arrow | 跨模块结构化数据交换 |
| 历史数据存储 | Apache Parquet | K 线、财务、因子数据 |
| 全文检索 | Tantivy | 公告、研报、新闻搜索 |
| 向量检索 | LanceDB | 研报语义搜索（按需引入） |
| 金融数值 | rust_decimal | 金额及精确十进制计算 |
| 脚本计算 | Python / PyO3 | 兼容量化金融生态 |
| 日志与追踪 | tracing + OpenTelemetry | Agent 可观测性 |
| 行情接入 | Longbridge OpenAPI 等 | 股票行情及市场数据 |

> 最值得投入精力的四个部分：**GPUI、Agent Harness、金融数据引擎、统一 Tool System**，共同决定长期扩展能力。

### 1.3 参考开源项目（共 14 项）

#### (1) Rust + GPUI 桌面应用
- **[Zed](https://github.com/zed-industries/zed)**（Rust / GPUI）：最重要的桌面架构参考。重点研究 Workspace、Pane、Entity、Action、快捷键系统、Agent Panel 和异步事件驱动架构。
- **[GPUI Kit](https://github.com/longbridge/gpui-kit)**（Rust / GPUI）：原 `gpui-component` 仓库已重定向至 `gpui-kit`。适合作为基础组件库，避免重复开发表格、菜单、面板和输入控件。
- **[Longbridge Lite](https://github.com/longbridge/longbridge-lite)**（Rust / GPUI / QuickJS）：与技术选型高度相关的股票应用参考。其原生图表设计涉及 GPUI Path 绘制、行情缓存、交易日处理以及图表几何计算（参见 [charts-implementation-plan.md](https://github.com/longbridge/longbridge-lite/blob/main/docs/charts-implementation-plan.md)）。

#### (2) 股票投研与金融终端
- **[OpenBB](https://github.com/OpenBB-finance/OpenBB)**（注：原文附链 `[github.com](https://github.com/openbq-org/OpenBB)`）：重点参考金融数据标准化、Provider 插件架构、Widget 系统，以及如何让 Agent 获取当前工作区的数据上下文。
- **[FinceptTerminal](https://github.com/Fincept-Corporation/FinceptTerminal)**：重点参考金融终端的信息密度、功能模块划分、行情展示、宏观数据及多资产分析，适合研究产品功能。
- **[Dexter](https://github.com/virattt/dexter)**：自主金融深度研究 Agent。重点学习任务规划、金融工具调用、研究结果验证和自主迭代。
- **[FinRobot](https://github.com/AI4Finance-Foundation/FinRobot)**（[文档站点](https://ai4finance-foundation.github.io/FinRobot/)）：重点参考财务建模、DCF 估值、研报生成、投资逻辑验证，以及确定性计算与 LLM 推理分离的设计思想。
- **[TradingAgents](https://github.com/TauricResearch/TradingAgents)**：重点参考基本面分析师、市场分析师、多空研究员、风险分析师等角色的工作流设计，不建议直接将整个框架作为产品内核。

#### (3) 其他值得收藏的项目（6 项）

| 项目 | 参考价值 |
|---|---|
| [Qlib](https://github.com/microsoft/qlib) | 量化研究、因子、机器学习 |
| [NautilusTrader](https://github.com/nautechsystems/nautilus_trader) | Rust 金融引擎、事件驱动、回测 |
| [AKShare](https://github.com/akfamily/akshare) | 中国金融数据接口 |
| [AI Hedge Fund](https://github.com/virattt/ai-hedge-fund) | 多投资风格 Agent |
| [Longbridge OpenAPI](https://github.com/longbridge/openapi) | Rust 行情 SDK |
| [Awesome Finance Agents](https://github.com/aowang-ai/awesome-finance-agents) | 金融 Agent 项目索引 |

### 1.4 Agent 内核选型与三层拆分（第一轮方案）

建议将 Agent 系统拆分为三个层次（避免全部绑定在一个框架上）：
- **Model SDK**：负责模型调用和供应商适配。
- **Agent Harness**：负责执行循环、上下文、工具、权限、会话及任务状态。
- **Finance Skills**：负责金融领域的研究能力。

| 项目 | 语言 | 定位 | 推荐程度 |
|---|---|---|---|
| [Rig](https://github.com/0xPlaygrounds/rig) | Rust | LLM SDK + Agent Runtime | ★★★★★ |
| [Goose](https://github.com/aaif-goose/goose) | Rust | 完整通用 Agent | ★★★★★ |
| [Codex](https://github.com/openai/codex) | Rust | 工程化 Agent Harness | ★★★★★ |
| [Pi](https://github.com/badlogic/pi-mono) | TypeScript | 极简可扩展 Harness | ★★★★★ |
| [Zed](https://github.com/zed-industries/zed) | Rust | Agent 与原生 GUI 集成 | ★★★★★ |
| [LangGraph](https://github.com/langchain-ai/langgraph) | Python / JS | 状态图与工作流 | ★★★☆☆ |

#### 方案 A：Rig + 自研 Harness（首选）
Rig（[README](https://github.com/0xPlaygrounds/rig/blob/main/README.md)）已提供多模型适配、流式输出、Tool Calling、Agent Hooks、会话管理及向量数据库集成，具备模块化 crate 设计。上层 Harness 由自己掌控：

```mermaid
flowchart TD
    APP["Finance Research Application (GPUI Desktop / CLI / API)"]
    subgraph HARNESS["Custom Agent Harness（核心自研资产）"]
        H1["Session & Context"]
        H2["Agent Loop"]
        H3["Tool Registry"]
        H4["Permission & Budget"]
        H5["Task Scheduler"]
        H6["Artifacts & Evidence"]
    end
    RIG["Rig / LLM SDK"]
    TOOLS["Financial Tools / MCP"]
    MP["Model Providers"]
    DCE["Data & Compute Engine"]

    APP --> HARNESS
    HARNESS --> RIG
    HARNESS --> TOOLS
    RIG --> MP
    TOOLS --> DCE
```

> 注意：Rig 目前仍处于 pre-1.0 阶段，API 可能存在破坏性更新，建议增加内部适配层并锁定依赖版本。

#### 方案 B：Goose 作为完整 Agent 基础
Goose 采用 Rust 开发，具有完整 Agent 执行系统和扩展机制且支持 MCP。值得学习工具扩展、模型抽象、权限控制、上下文压缩、会话恢复及任务执行。但作为通用 Agent 产品，直接 Fork 会引入大量与投研业务无关的能力，**适合借鉴架构或评估后复用部分模块**。

#### 方案 C：参考 Codex + Pi，自研轻量 Rust Agent 内核

| Agent 能力 | 主要参考 |
|---|---|
| Agent Loop | Pi |
| 模型供应商抽象 | Rig |
| Session 持久化 | Codex / Goose |
| 上下文管理 | Pi / Codex |
| Tool Calling | Rig / Goose |
| 沙箱和权限审批 | Codex |
| 插件扩展 | Goose / Pi |
| UI 事件驱动 | Zed |
| 金融研究任务 | Dexter |

### 1.5 整体系统架构与产品 UI 设计

```mermaid
flowchart TD
    subgraph UI["GPUI Workspace"]
        W1["Watchlist"]
        W2["Charts"]
        W3["Documents"]
        W4["Agent Panel"]
    end
    CMD["Application Commands / Domain Events"]
    subgraph AR["Agent Runtime"]
        AR1["LLM / Context"]
        AR2["Research Planning"]
        AR3["Session / Task State"]
        AR4["Skills / Subagents"]
    end
    subgraph FE["Finance Engine"]
        FE1["Market Data"]
        FE2["Fundamentals / Valuation"]
        FE3["Indicators / Factors"]
        FE4["Portfolio / Risk"]
    end
    TR["Unified Tool Registry (Native Tools · MCP · Python Worker)"]
    SQL["SQLite (App State)"]
    DUCK["DuckDB (Analytics)"]
    TAN["Tantivy (Search)"]
    EXT["Market APIs / Filings / News / Parquet"]

    UI --> CMD
    CMD --> AR
    CMD --> FE
    AR <--> FE
    AR --> TR
    FE --> TR
    TR --> SQL
    TR --> DUCK
    TR --> TAN
    SQL --> EXT
    DUCK --> EXT
    TAN --> EXT
```

**最关键架构原则**：**人类通过 UI 操作软件，Agent 通过 Tool 操作软件，两者共享同一套底层业务服务。**（如人类和 Agent 均可调用 `add_indicator` 添加均线或创建股票对比表，而非让 Agent 模拟鼠标点击操作自己的软件。）

#### Zed 风格产品界面布局与 Workspace 对象映射
概念稿布局（以 `ALPHA — Research Workspace` 为例）：
- **最左侧活动栏**：搜索、列表、分栏、模型/分析、设置图标导航。
- **左侧边栏**：`WATCHLIST`（自选股及涨跌幅列表）+ `RESEARCH`（按主题分组的研究目录树，如 Semiconductor → NVDA Thesis / Earnings Review / Peer Comparison、Portfolio → Risk Analysis）。
- **中间主工作区**：顶部标签页（如 `NVDA · Chart`、`Financials`、`Research.md`）、上方 K 线+成交量+均线图（1D/1W/1M/1Y 切换）、下方数据标签页（Financials / Valuation / Evidence，展示 Revenue、Gross Margin、Operating Income、Free Cash Flow 等 FY 对比表）。
- **右侧 Agent 执行面板（`RESEARCH AGENT`）**：用户提问框、动态 `Research plan` 步骤进度追踪（完成 ✓ / 进行中 ◉ / 待执行 ○，如 Fetch financial statements → Analyze revenue segments → Calculate valuation multiples → Compare with industry peers → Generate research memo）、工具调用卡片（如 `Tool: compare_valuation`）、持久化 `Artifacts` 列表（如 `Peer comparison.table`）以及带 `+ Context` 的输入框。
- **底部状态栏**：数据源连接状态（`Market Data Connected`）、工作区模式（`Local Workspace`）、活跃 Agent 数量（`1 Active Agent`）。

| Workspace 对象 | 类似于编程 IDE 中的 |
|---|---|
| 股票列表 | 文件树 |
| K 线图 | 编辑器 |
| 财务报表 | 数据编辑器 |
| 投资逻辑 | Markdown 文档 |
| 选股策略 | 脚本文件 |
| 金融工具 | 命令系统 |
| Agent Panel | Coding Agent |
| 估值模型 | Notebook |
| 研究证据 | References |
| 回测与验证 | Tests |

> Agent 生成的内容不应只是 Markdown 聊天消息，而应该是**持久化的、能够重新编辑和计算的 Artifact**。

### 1.6 Agent 工具系统与双协议设计

第一版建议实现的 16 个工具：

| 分类 | Tool | 分类 | Tool |
|---|---|---|---|
| 行情 | `get_quote` | 选股 | `screen_stocks` |
| 历史数据 | `get_candles` | 数据查询 | `query_financial_data` |
| 财务 | `get_financial_statements` | 图表 | `create_chart` |
| 公告 | `search_filings` | 工作区 | `open_workspace_item` |
| 新闻 | `search_news` | 自选股 | `update_watchlist` |
| 估值 | `calculate_dcf` | 研报 | `create_research_report` |
| 同行业比较 | `compare_companies` | 证据管理 | `attach_evidence` |
| 技术指标 | `calculate_indicators` | 代码执行 | `execute_python` |

Rust 强类型工具定义示例：
```rust
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct GetCandlesInput {
    pub symbol: String,
    pub start_date: String,
    pub end_date: String,
    pub interval: CandleInterval,
    pub adjustment: Adjustment,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct GetCandlesOutput {
    pub candles: Vec<Candle>,
    pub source: String,
    pub as_of: DateTime<Utc>,
}
```

通过统一的 Tool Registry 注册，同时提供内部调用和外部 MCP 调用（推荐官方 Rust MCP SDK：[rmcp](https://github.com/modelcontextprotocol/rust-sdk)，同时支持 Client 与 Server）。

#### MCP 与 ACP 双协议定位
```mermaid
flowchart TD
    EXT["External Agent (Claude / Codex / Custom Agent)"]
    ACP["ACP"]
    MCP["MCP"]
    CLIENT["GPUI Agent Client (Session / Events / UI)"]
    SERVER["Finance MCP Server (Tools / Data / Analysis)"]
    WS["Financial Research Workspace"]

    EXT --> ACP --> CLIENT --> WS
    EXT --> MCP --> SERVER --> WS
```
- **MCP**：让外部 Agent 使用你的金融数据和工具。
- **[ACP（Agent Client Protocol）](https://github.com/agentclientprotocol/agent-client-protocol)**：让你的软件成为外部 Agent 的交互宿主（前提是对应 Agent 提供兼容实现或适配器）。

### 1.7 金融数据引擎与本地存储（第一轮）

| 市场 | 数据源 |
|---|---|
| A 股 | AKShare、Tushare、授权商业数据源 |
| 港股 | Longbridge OpenAPI、Futu OpenAPI |
| 美股行情 | Longbridge、Massive、Alpaca |
| 美股财报 | SEC EDGAR |
| 美股基本面 | Financial Modeling Prep |
| 宏观经济 | FRED |
| 国际经济 | World Bank、IMF |
| 新闻与公告 | 官方披露平台、授权新闻 API |

统一 `MarketDataProvider` Trait 设计：
```rust
#[async_trait]
pub trait MarketDataProvider: Send + Sync {
    async fn quote(
        &self,
        symbol: &Symbol,
    ) -> Result<Quote>;

    async fn candles(
        &self,
        request: CandleRequest,
    ) -> Result<Vec<Candle>>;

    async fn fundamentals(
        &self,
        symbol: &Symbol,
    ) -> Result<FinancialStatements>;
}
```
数据引擎需统一处理：**复权、股票代码、交易日历、币种、时区、财报周期、数据缓存和来源追踪**。同时高度注意金融数据授权合规（API 可获取数据 ≠ 可重新分发给商业软件用户）。

本地存储分工：
1. **SQLite**：用户状态、会话、任务、自选股、研究笔记、工具执行日志。
2. **DuckDB + Parquet**：历史行情、财务数据、因子计算、选股与分析型 SQL。
3. **Tantivy**：财报、公告、新闻、研究笔记的全文检索。
4. **LanceDB（后期引入）**：文档向量、语义检索、历史研究知识召回。
> 第一版甚至只需要 SQLite + DuckDB；Python 执行建议用独立 Worker 进程而非放进 GUI 主进程（PyO3 是受信任计算模块集成方式，并非安全沙箱）。

### 1.8 Agent 内核核心设计、Skills 与事件流

不建议第一版做十几个互相聊天的 Agent，应先做一个足够强的通用 **Research Agent**，赋予不同 Skills，必要时再动态生成 Subagent。

```mermaid
flowchart TD
    REQ["Research Request"] --> RA["Research Agent (Plan · Context · Budget)"]
    RA --> FA["Fundamental Analysis"]
    RA --> TA["Technical Analysis"]
    RA --> NF["News & Filings"]
    FA --> EV["Evidence Verification (Source · Accuracy · Consistency)"]
    TA --> EV
    NF --> EV
    EV -- "Retry if insufficient evidence" --> RA
    EV --> ART["Research Artifacts (Reports · Charts · Tables)"]
```

**Skills 目录结构（类似 Coding Agent 的 `SKILL.md` 机制）**：
```text
skills/
├── fundamental-analysis/SKILL.md
├── technical-analysis/SKILL.md
├── dcf-valuation/SKILL.md
├── earnings-analysis/SKILL.md
├── sector-research/SKILL.md
├── portfolio-analysis/SKILL.md
└── investment-memo/SKILL.md
```
支持用户自定义新增投研方法（价值投资分析、财报超预期分析、行业景气度分析、成长股筛选等）。

**AgentEvent 枚举（GPUI 通过 Tokio Channel 订阅事件流并更新 Entity）**：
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
> **金融 Agent 需要能够被审计，而不仅仅是能够回答问题**：研报中的营收数据应可点击查看原始财报、报告期、计算公式、数据供应商和获取时间。这类证据链比增加更多 Agent 角色更有价值。

### 1.9 目标 Cargo Workspace 结构与第一轮开发路线

目标 Monorepo 结构 `alpha-terminal/`（早期可合并为 `desktop`、`agent`、`finance`、`storage`、`protocol` 5 个模块）：
```text
alpha-terminal/
├── apps/
│   ├── desktop/              # GPUI desktop
│   ├── cli/                  # Headless research CLI
│   └── mcp-server/           # External agent access
├── crates/
│   ├── ui/                   # Shared UI components
│   ├── workspace/            # Tabs, panes, dock
│   ├── charting/             # Native financial charts
│   ├── agent-core/           # Agent loop
│   ├── agent-session/        # History and context
│   ├── agent-tools/          # Tool registry
│   ├── agent-skills/         # Skill loader
│   ├── agent-providers/      # Rig adapter
│   ├── agent-acp/            # External agent protocol
│   ├── finance-core/         # Financial domain models
│   ├── market-data/          # Market data service
│   ├── fundamentals/         # Financial statements
│   ├── indicators/           # Technical indicators
│   ├── valuation/            # DCF, multiples
│   ├── portfolio/            # Portfolio analysis
│   ├── provider-longbridge/
│   ├── provider-edgar/
│   ├── provider-akshare/
│   ├── storage/
│   ├── search/
│   ├── artifacts/
│   └── telemetry/
├── workers/python/
├── skills/
├── migrations/
├── assets/
└── Cargo.toml
```

#### 第一轮 MVP 开发清单（16 项）
- **Phase 1 · 基础投研终端**
  - [ ] GPUI Workspace 和 Dock
  - [ ] 行情、自选股和原生 K 线
  - [ ] SQLite + DuckDB
  - [ ] 第一个行情 Data Provider
- **Phase 2 · Agent 内核**
  - [ ] Rig 模型适配
  - [ ] Agent Loop 与 Tool Registry
  - [ ] 流式 Agent Panel
  - [ ] 会话持久化、取消任务和预算控制
- **Phase 3 · 深度投研**
  - [ ] 财报与公告检索
  - [ ] 估值计算和同行比较
  - [ ] Skills 系统
  - [ ] 结构化研报、图表及证据链
- **Phase 4 · Agent 平台化**
  - [ ] MCP Server 与 Client
  - [ ] ACP 外部 Agent 接入
  - [ ] Python 沙箱 Worker
  - [ ] 定时研究、Subagent 与任务调度

**第一版明确不做**：自动实盘交易、复杂的多 Agent 辩论、分布式服务、完整量化回测平台、自研本地大模型推理引擎。

第一轮最终收敛 YAML（略，见后续轮次收敛）与源码阅读优先级：**Zed → Longbridge Lite → Rig → Pi → Goose → Codex → Dexter → OpenBB**（注：未实际编译测试兼容性，立项前需验证 GPUI 依赖版本、开源许可证及金融数据授权）。

---

## 第二轮：Rust 原生依赖深度复核与 Pi 评估（原文件 L815–L1654）

本轮严格区分三个概念：**直接依赖**（通过 Cargo 引入，Rust 进程内调用）、**协议集成**（通过 ACP、RPC、HTTP 调用独立 Agent 进程）、**源码参考**（学习设计，不引入运行时和依赖）。核心结论修正：**不推荐将 Pi 作为内置 Agent 内核，也不推荐直接 Fork 完整的 Goose 或 Codex**。

### 2.1 重新审视 Pi（TypeScript 原版 vs Rust 版）

#### 原版 Pi：[earendil-works/pi](https://github.com/earendil-works/pi)（原 `badlogic/pi-mono`，[README](https://upd.dev/badlogic/pi-mono/src/branch/main/README.md)）
| 属性 | 实际情况 |
|---|---|
| 实现语言 | TypeScript |
| 运行时 | Node.js 22.19+ |
| 许可证 | MIT |
| Agent SDK | TypeScript SDK |
| 外部调用 | RPC、JSON、CLI |
| 原生 Rust 库 | 不提供 |
| 内置权限隔离 | 不提供完整的权限隔离系统 |

若嵌入 Pi 原版，架构会退化为跨进程桥接：
```mermaid
flowchart TD
    GPUI["GPUI Application (Rust)"]
    PI["Pi Agent (Node.js + TypeScript)"]
    FIN["Rust Financial Engine"]
    GPUI <-- "RPC / IPC" --> PI
    PI <-- "MCP / IPC Adapter" --> FIN
```
这会带来 Node.js 分发、进程生命周期管理、RPC 序列化、状态同步、错误传播和跨语言调试成本，因此**原版 Pi 仅作架构参考或外部可选 Agent**。

#### Rust 版 Pi：[pi_agent_rust](https://docs.rs/crate/pi_agent_rust/latest)
公开文档显示版本为 `0.9.0`，目标为原生 Rust Coding Agent，已声明不再追求与 TS Pi 完全兼容，交付目标主要是名为 `pi` 的终端程序。值得阅读源码，但尚不能直接视为稳定商业嵌入式 SDK。

### 2.2 Rust Agent 内核深度重评（9 项目对比）

| 项目 | 实际定位 | 原生嵌入 | 选型意见 |
|---|---|---|---|
| **Rig** | LLM SDK + Agent Runtime | 支持 | 首选候选 |
| **genai** | 多模型 Provider SDK | 支持 | 首选候选 |
| **Everruns** | 可嵌入的 Agent Harness | 支持 | 重点评估 |
| **AutoAgents** | 多 Agent 框架 | 支持 | 备选 |
| Goose | 完整通用 Agent | 可复用部分 crate | 不直接引入整体 |
| Codex | 完整 Coding Agent | 更适合协议接入 | 源码参考 |
| Pi Rust | Rust Coding Agent | 需要进一步验证 | 源码参考 |
| Pi | TypeScript Agent Harness | 不支持直接 Cargo 集成 | 排除默认内核 |
| LangGraph | Python / JS 工作流 | 不支持 | 排除 |

1. **[Rig](https://github.com/0xPlaygrounds/rig)（0.47.2）**（[rig-core](https://docs.rs/rig-core/latest/rig_core/) · [rig-agent](https://docs.rs/rig-agent/latest/rig_agent/) · [Agent 结构体](https://docs.rs/rig/latest/rig/struct.Agent.html)）：
   - 模块拆分清晰：`rig-core`（模型、消息、工具、供应商抽象）、`rig-agent`（Agent Loop、Hooks、sans-I/O 状态机、工具执行）、`rig-rmcp`（MCP 集成）、`rig-cassette`（记录与回放适配）。
   - `rig-agent` 关键能力：`AgentRun`（可序列化运行状态）、`AgentRunner`（控制执行）、`AgentHook`（插入自定义逻辑）、`stream()`（流式文本及工具事件）、`run_channel()`（运行过程与事件流分离）、`resume()`（恢复持久化运行）。
   - 结论：若追求快速交付高质量 MVP，Rig 最值得优先验证。
2. **[rust-genai](https://github.com/jeremychone/rust-genai)（0.7.7）**（[docs.rs](https://docs.rs/genai/latest/genai/) · [crate](https://docs.rs/crate/genai/latest)）：
   - 专注于统一多模型供应商接口：支持 OpenAI、Anthropic、Gemini、Ollama、DeepSeek、Kimi、GLM、通义千问、OpenRouter 等，提供流式响应、Tool Calling、推理内容保留、自定义 Endpoint、模型路由和 TLS 后端选择。
   - **genai vs Rig 对比**：

| 能力 | genai | Rig |
|---|---|---|
| 模型适配 / 流式响应 / Tool Calling 协议 | 有 | 有 |
| 自动工具执行循环 / Agent 状态机 / Agent Hooks | 自行实现 | 有 |
| 自定义投研架构 | 自由度高 | 需要适配 |
| MVP 开发速度 | 较慢 | 较快 |

   - 若选择 `genai + Custom Rust Agent Harness`，自研层承担 `Agent Loop`、`Session State`、`Tool Registry`、`Context Management`、`Permission Policy`、`Research Evidence`。
3. **[Everruns](https://github.com/everruns/everruns)**（[文档](https://docs.everruns.com/docs/) · [简介](https://docs.everruns.com/getting-started/introduction/) · [crate README](https://github.com/everruns/everruns/blob/main/crates/everruns/README.md)）：
   - 定位接近：Rust 编写的可嵌入、可持久化 Agent Harness，MIT 协议，嵌入式模式无需独立服务器或 PostgreSQL，支持类型安全 Tool、Agent/Session/Turn/Event 抽象、取消与生命周期 Hooks、可选本地持久化及 MCP/工作区/文件系统扩展。
   - 风险：pre-1.0 阶段，维护规模与长期 API 稳定性待验证，存在实验性变化，加入验证名单但暂不绑定。
4. **[Goose](https://github.com/aaif-goose/goose)**（Apache-2.0，[Cargo.toml](https://github.com/aaif-goose/goose/blob/main/Cargo.toml) · [crates/goose/Cargo.toml](https://github.com/aaif-goose/goose/blob/main/crates/goose/Cargo.toml)）：
   - 已拆分 `goose`、`goose-agent`、`goose-providers`、`goose-context-management`、`goose-sdk-types`、`goose-mcp` 等模块，但完整版本包含 HTTP 服务、OAuth、SQLx、MCP、ACP、文件系统、进程管理、本地推理及语音等大量应用层设施，直接引入会导致双会话/双工具/双权限模型冲突。可研究 `goose-agent` 和 `goose-providers` 源码。
5. **[Codex](https://github.com/openai/codex)**（[App Server 协议](https://github.com/openai/codex/blob/main/codex-rs/app-server/README.md)）：
   - 权限审批、上下文管理、任务中断、恢复和沙箱工程极佳，但深度耦合代码编辑/Shell/文件系统。未来用户写量化策略时可通过 App Server 协议作为外部 Agent 接入，不作为软件默认内核。

**三类目标选择路径**：尽快实现高质量 MVP → `Rig Core + Rig Agent`；打造完全自主 Rust Agent 内核 → `genai + Custom Harness`；希望可恢复长任务执行 → 验证 `Everruns`。建议用 Rig 与 genai 先做同一小型投研任务的 PoC。

### 2.3 GPUI 技术栈、许可证与 Longbridge Lite 核查

1. **GPUI、GPUI Kit 与 GPUI Fast 关系**：
   [GPUI Kit](https://github.com/longbridge/gpui-kit)（[README](https://github.com/longbridge/gpui-kit/blob/main/README.md?plain=1)）已发展为包含 `gpui-base`、`gpui-component`、`gpui-shell` 的完整桌面基础设施（当时版本 `0.12`），默认使用上游固定快照 `gpui-pre`，可选切 `GPUI Fast` 性能分支。

| 项目 | 是否引入 | 原因 |
|---|---|---|
| GPUI | 是 | 原生渲染基础（由 `gpui-kit` 携带） |
| gpui-kit | 是 | 应用基础设施及组件（`gpui-kit = "0.12"`） |
| gpui-base | 间接引入 | 窗口、Root 等基础能力 |
| gpui-component | 是 | 表格、Dock、菜单、输入框 |
| gpui-shell | 否 | 第一版没有 JS 应用运行时需求 |
| gpui-fast | 暂缓 | 根据真实性能测试决定 |

   > **强警告**：不要随意同时引入 Zed Git main 上的 GPUI 和 `gpui-kit`，不同版本即使类型名相同也属不同 crate 实例，会导致 `Entity`、`Context`、`Window` 类型不兼容。
2. **Zed 许可证风险核查**：
   - Zed 应用主体：**GPL-3.0-or-later**（不可默认将 Zed 的 Workspace、Editor、Agent Panel 等源码直接复制进闭源商业项目，需逐个 crate 核对许可证）。
   - GPUI 框架（[crates/gpui/Cargo.toml](https://github.com/zed-industries/zed/blob/main/crates/gpui/Cargo.toml)）：**Apache-2.0**。
   - GPUI Kit：**Apache-2.0**。
3. **Longbridge Lite 定位调整**：
   检查其 [Cargo.toml](https://github.com/longbridge/longbridge-lite/blob/main/Cargo.toml) 发现其通过 `gpui-shell` 引入 QuickJS 运行 JavaScript 应用。调整为：仅参考其股票终端 UI、行情展示与交互逻辑，**不采用 JS Shell 架构**，纯 Rust 实现金融 Workspace。

### 2.4 金融数据依赖逐项审查（第二轮）

1. **SQLite：[SQLx](https://github.com/launchbadge/sqlx) vs rusqlite**
   - SQLx 异步、内置连接池与 Migration、支持 PostgreSQL 扩展，适合多 Agent 并发任务与异步写入（底层仍为 SQLite C 库）；rusqlite 为同步轻量备选。
   - 工程注意：开启 SQLite **WAL 模式**、设置合理 **busy timeout**、控制事务时长（异步 API 不会把 SQLite 变成多写入者数据库）。
2. **DuckDB vs Polars vs Arrow vs Parquet**
   - 第一版：**引入 [DuckDB](https://duckdb.org/docs/current/clients/rust)（`bundled` feature 编译 C API）、暂缓 [Polars](https://docs.rs/polars/latest/polars/index.html)（feature 过重）、按需 [Arrow](https://github.com/apache/arrow-rs) 与 Parquet**。
   - 选用 DuckDB 的核心原因：LLM 极擅长 SQL（如 `SELECT symbol, revenue_yoy, gross_margin, pe_ttm FROM latest_fundamentals WHERE revenue_yoy > 0.20 AND gross_margin > 0.50 ORDER BY pe_ttm ASC;`），且 DuckDB 已内置聚合、窗口函数、Parquet 读写和 Arrow 交换。
   - 安全注意：严禁直接暴露无限制 DuckDB Connection 给 Agent，必须禁用/限制外部文件访问、网络访问、扩展加载和写入操作，并设内存、超时与行数上限。
3. **全文与向量检索：[Tantivy](https://github.com/quickwit-oss/tantivy) & [LanceDB](https://docs.rs/lancedb/latest/lancedb/)**
   - 演进三阶段：MVP 用 **SQLite FTS5** → 海量研报公告/复杂字段检索用 **Tantivy**（中文配 jieba 分词）→ 语义召回阶段再评估 **LanceDB**（本轮暂不引入，避免编译体积、索引同步与依赖协调问题）。
4. **[rust_decimal](https://github.com/paupino/rust-decimal)**：使用稳定的 `1.x`（`features = ["serde", "macros"]`），避开不稳定的 2.0 Alpha。精准类型分工如下：

| 数据 | 推荐类型 | 数据 | 推荐类型 |
|---|---|---|---|
| 股票价格 | Decimal | 收益率 | f64 |
| 持仓成本 | Decimal | 回归分析 | f64 |
| 交易金额 | Decimal | 技术指标 | f64 |
| 股数、成交量 | i64 / u64 或碎股用 Decimal | 图表坐标 | f32 |

   > 财务计算还必须明确货币、精度和舍入规则。
5. **[PyO3](https://docs.rs/crate/pyo3/latest)**：纯 Rust 主程序不默认引入，避免 Python 动态库版本和分发打包复杂度（[构建分发指南](https://docs.rs/crate/pyo3/latest/source/guide/src/building-and-distribution.md)）。需要 Pandas/NumPy/SciPy/AKShare/Qlib 时通过独立 Python Worker 进程并施加资源、文件与网络隔离。
6. **行情与金融数据源：[Longbridge OpenAPI](https://github.com/longbridge/openapi)（[Rust README](https://github.com/longbridge/openapi/blob/main/rust/README.md)）**
   包含 7 大 Context：`QuoteContext`（行情/K线/期权/自选股）、`FundamentalContext`（财报/估值/股息/公司信息）、`ContentContext`（新闻/社区）、`MarketContext`（市场状态/指数成分）、`CalendarContext`（财报/分红/IPO/宏观日历）、`PortfolioContext`（汇率/组合盈亏）、`TradeContext`（订单/资产/持仓）。第一版仅引入行情与研究，不注册下单工具。建议扩展顺序：Longbridge → SEC EDGAR → FRED → Tushare → AKShare（Python Worker）→ 商业 API。

### 2.5 MCP 与 ACP 优先级区分（第二轮）

- **MCP（第一阶段支持）**：软件内部 Rust 模块间无需经 MCP 通信；Built-in Agent 直接调用 Tool Registry，External Agent 通过 MCP Server 调用同一套 Tool Registry：
```mermaid
flowchart TD
    A["GPUI"] --> C["Finance Services"]
    B["Built-in Agent"] --> T["Tool Registry"]
    E["External Agent"] --> M["MCP Server"]
    M --> T
    T --> C
    C --> D["Data Engine"]
```
- **ACP（第二阶段 / 可选集成层）**：[ACP Rust SDK](https://github.com/agentclientprotocol/rust-sdk) 原始设计仍面向 Coding Agent 与编辑器（不原生理解估值模型、K 线配置、财报引用、研究证据），因此**内部设计自研 Agent Event 和 Artifact 协议，外部再通过 ACP Adapter 兼容**。

### 2.6 第二轮修订后完整依赖清单（31 项）

| 模块 | 推荐依赖 | 优先级 | 模块 | 推荐依赖 | 优先级 |
|---|---|---|---|---|---|
| GUI | `gpui-kit` | 核心 | 取消任务 | `tokio-util` | 核心 |
| 异步运行时 | `tokio` | 核心 | 流式操作 | `futures` | 核心 |
| Agent SDK | `rig-core` + `rig-agent` | 核心候选 | 行情数据 | `longbridge` | 核心候选 |
| 替代模型 SDK | `genai` | 二选一 | 密钥存储 | `keyring` | 正式发布前 |
| MCP | `rmcp` | 核心 | Markdown 解析 | `pulldown-cmark` | 按需 |
| HTTP | `reqwest` | 核心 | 缓存 | `moka` | 按需 |
| 序列化 | `serde`、`serde_json` | 核心 | 数值矩阵计算 | `nalgebra` / `ndarray` | 按需 |
| 工具 Schema | `schemars` | 核心 | 全文搜索 | `tantivy` | 第二阶段 |
| 错误处理 | `thiserror`、`anyhow` | 核心 | 数据计算 | `polars` | 第二阶段 |
| 应用数据库 | `sqlx` + SQLite | 核心 | 向量检索 | `lancedb` | 第二阶段 |
| 分析数据库 | `duckdb` | 核心 | 外部 Agent | `agent-client-protocol` | 第二阶段 |
| 金融数值 | `rust_decimal` | 核心 | Python 集成 | 独立 Worker | 第二阶段 |
| 时间 | `chrono`、`chrono-tz` | 核心 | 分布式追踪 | `opentelemetry` | 第二阶段 |
| 唯一标识 | `uuid` | 核心 | JS Runtime / Pi / 完整 Goose | 不引入 | 排除 |
| 日志 | `tracing`、`tracing-subscriber` | 核心 | | | |

### 2.7 推荐 Agent 内核架构、接口抽象与工具设计

```mermaid
flowchart TD
    FE_APPS["GPUI Desktop · Headless CLI · MCP Server"]
    APP_SVC["Application Services (Commands · Queries · Domain Events)"]
    subgraph RR["Research Runtime（独立于 GPUI）"]
        R1["Agent Sessions & Context Builder"]
        R2["Tool Execution & Skills Loader"]
        R3["Permission Policy & Task Checkpoints"]
        R4["Evidence Store & Artifact Manager"]
    end
    LLM["LLM Backend (Rig / genai)"]
    FIN["Finance Engine (Data · SQL · Valuation)"]
    STORE["SQLite · DuckDB · Market APIs"]

    FE_APPS --> APP_SVC --> RR
    RR --> LLM
    RR --> FIN
    LLM --> STORE
    FIN --> STORE
```

1. **`agent-core` 零 GUI 依赖**：严禁出现 `gpui::Context`、`gpui::Window`、`gpui::Entity`，确保可在 CLI 与服务端独立测试运行。
2. **`AgentBackend` 应用侧抽象接口**：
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
规划实现：`RigBackend`（第一版唯一实现）、`NativeBackend`、`EverrunsBackend`、`ExternalAgentBackend`。
3. **结构化 `ToolOutput` 与“数据引用”原则**：
```rust
pub struct ToolOutput {
    pub summary: String,
    pub artifact_ids: Vec<ArtifactId>,
    pub evidence: Vec<EvidenceRef>,
    pub structured_data: serde_json::Value,
}
```
面对 10 万条 K 线等大数据，工具应存入本地数据引擎并仅返回引用摘要（**让 Agent 持有数据引用，而不是持有全部数据**）：
```json
{
  "dataset_id": "market_data_001",
  "row_count": 100000,
  "columns": ["date", "open", "high", "low", "close"],
  "summary": "Historical daily OHLC data",
  "source": "market_data_provider"
}
```

### 2.8 源码阅读优先级（12 项）与 Agent Kernel PoC 清单（16 项）

| 优先级 | 项目 | 重点研究内容 | 优先级 | 项目 | 重点研究内容 |
|---|---|---|---|---|---|
| 01 | GPUI Kit | 原生组件、表格、Dock | 07 | Goose | 权限、工具扩展、上下文管理 |
| 02 | Rig | Agent Runtime、状态机、Hooks | 08 | Codex | 任务生命周期、安全、恢复 |
| 03 | rust-genai | 多模型协议抽象 | 09 | Dexter | 金融研究 Agent 工作流 |
| 04 | Everruns | 可持久化 Agent Harness | 10 | NautilusTrader | Rust 金融领域模型、事件驱动 |
| 05 | Zed | Workspace、Agent UI | 11 | OpenBB | 数据 Provider 及金融工具 |
| 06 | Longbridge OpenAPI | 金融数据领域模型 | 12 | Pi | Agent Loop 和扩展机制思想 |

#### Agent Kernel PoC 16 项验证清单（Rig / genai / Everruns 同任务对比）
- **基础执行**
  - [ ] 支持 OpenAI、Claude、DeepSeek 等目标模型
  - [ ] 支持流式文本及 Tool Calling
  - [ ] 支持并行或受控串行的工具调用
  - [ ] 支持任务取消和超时
- **金融业务适配**
  - [ ] 能直接注册 Rust 强类型工具
  - [ ] 能够返回 Artifact 和数据集引用
  - [ ] 支持工具执行前权限检查
  - [ ] 支持 Token、费用和工具次数限制
- **桌面集成**
  - [ ] 可独立于 GPUI 运行
  - [ ] 事件流能够驱动 GPUI 界面
  - [ ] 支持会话及任务持久化
  - [ ] 异常退出后能够恢复或安全终止
- **工程质量**
  - [ ] macOS、Windows、Linux 构建验证
  - [ ] 编译时间及二进制体积测试
  - [ ] 依赖许可证及安全审计
  - [ ] 模型协议兼容和错误恢复测试

> 重点验证 5 类异常场景：**工具执行到一半取消任务、网络中断、模型返回非法 JSON、行情 API 限流、上下文超限**。

第二轮收敛后精简目录 `research-terminal/`（6 个 crate：`desktop`、`workspace`、`agent`、`finance`、`storage`、`protocol`），延后 `Polars`、`LanceDB`、`Tantivy`、`ACP`、`Python Worker`、`Multi-Agent`，强调核心研发投入在 **Finance Harness**。

---

## 第三轮：BYOK + FMP 唯一数据源 + 全依赖审核（原文件 L1656–L2706）

### 3.1 最终确定的 12 项产品原则

| 项目 | 设计决策 | 项目 | 设计决策 |
|---|---|---|---|
| 应用形式 | 原生桌面应用 | 用户数据 | 默认本地存储 |
| 开发语言 | Rust（2024 Edition） | Agent | Rust 原生内置运行时 |
| UI | GPUI Kit | 外部运行时 | 不依赖 Node.js、Python |
| 大模型 | 用户自带 API Key（BYOK） | 研究方式 | Agent 调用结构化金融工具 |
| 金融数据 | FMP，第一版唯一数据源 | 自动交易 | 不支持 |
| 云端服务器 | MVP 不需要 | 数据源扩展 | 预留接口，不提前实现 |

> 边界声明：截至 2026 年 12 月 6 日基于公开文档与源码资料审核，当前环境未运行 Cargo 编译、未连接 crates.io、未使用真实 FMP Key 测试，正式立项需通过实机编译与接口验证。

### 3.2 FMP 作为唯一数据源：架构、条款与接口设计

#### (1) BYOK 直连架构
```mermaid
flowchart TD
    subgraph APP["Local Desktop Application"]
        WS["GPUI Research Workspace"]
        AG["Agent Runtime (Model API Key)"]
        FMPC["FMP Client (FMP API Key)"]
        CRED["OS Credential Store"]
        WS --> AG
        WS --> FMPC
        AG <--> FMPC
        AG --> CRED
        FMPC --> CRED
    end
    LLM["LLM Providers (OpenAI / Claude / Others)"]
    FMP["FMP Stable API (Financial Data)"]
    AG -- "Direct HTTPS" --> LLM
    FMPC -- "Direct HTTPS" --> FMP
```
客户端直连服务，不经过自建 API 中转服务器，两类密钥独立存储与使用。

#### (2) FMP 最新服务条款与 AI Use Policy（2026 年 11 月 17 日生效）
核查 [FMP Terms of Service](https://site.financialmodelingprep.com/terms-of-service) 发现以下关键限制：
1. 个人订阅只允许规定范围内的个人用途。
2. 不允许未经许可重新分发金融数据。
3. 不允许通过缓存积累数据来规避订阅限制。
4. 向 AI 模型传输 FMP 数据存在专门的使用条件。
5. 不允许使用 FMP 数据进行模型训练或模型开发。
6. 官方明确允许符合条件的个人用户使用自己的 API Key 接入官方 FMP MCP 等获授权集成。

> **合规提醒**：不可认为“用户自带 FMP Key 就自动解决了数据授权问题”。个人自用可按个人计划验证；若准备公开发布或商业化，必须通过 [FMP 企业授权咨询](https://site.financialmodelingprep.com/enterprise-contact) 确认三大场景：**① 第三方 BYOK 桌面客户端展示数据；② Agent 将数据发送给模型进行推理；③ 本地缓存与导出研究报告**。

#### (3) FMP Client 设计与接口清单
不使用第三方 FMP SDK，直接使用 `reqwest + serde` 自研，统一使用官方 Stable API（`https://financialmodelingprep.com/stable/`），禁用已停止向新订阅提供支持的旧版 `/api/v3/` 和 `/api/v4/`（[FAQs](https://site.financialmodelingprep.com/faqs)），并通过 HTTP Header 传递 `apikey` 避免密钥泄露在 URL 访问日志中（[开发者文档](https://site.financialmodelingprep.com/developer/docs)）：
```http
GET /stable/profile?symbol=AAPL
Host: financialmodelingprep.com
apikey: YOUR_API_KEY
```

第一版支持的 16 个 FMP Stable Endpoints：

| 模块 | FMP Stable Endpoint | 优先级 | 模块 | FMP Stable Endpoint | 优先级 |
|---|---|---|---|---|---|
| 股票搜索 | `/search-symbol` | P0 | 关键财务指标 | `/key-metrics` | P0 |
| 公司搜索 | `/search-name` | P0 | 财务比率 | `/ratios` | P0 |
| 公司详情 | `/profile` | P0 | 股票筛选 | `/company-screener` | P1 |
| 股票报价 | `/quote` | P0 | 分析师预期 | `/analyst-estimates` | P1 |
| 历史 K 线 | `/historical-price-eod/full` | P0 | 股票新闻 | `/news/stock` | P1 |
| 利润表 | `/income-statement` | P0 | 财报电话会议 | `/earning-call-transcript` | P2 |
| 资产负债表 | `/balance-sheet-statement` | P0 | 收入构成 | `/revenue-product-segmentation` | P2 |
| 现金流量表 | `/cash-flow-statement` | P0 | 分时行情 | `/historical-chart/5min` | P2 |

#### (4) 订阅档位与 `ProviderCapabilities` 降级机制
（官网当前年付折算美元价格，各套餐均含滚动 30 天流量及数据权限限制，见 [FMP Pricing Plans](https://site.financialmodelingprep.com/pricing-plans)）

| 套餐 | 价格 | 频率限制 | 覆盖范围 |
|---|---|---|---|
| **Basic** | \$0 / 月 | 250 次请求 / 天 | 基础行情及公司资料 |
| **Starter** | \$19 / 月 | 300 次请求 / 分钟 | 美股、历史数据及基础财务 |
| **Premium** | \$49 / 月 | 750 次请求 / 分钟 | 更完整的基本面及分时行情 |
| **Ultimate** | \$99 / 月 | 3,000 次请求 / 分钟 | 全球市场及财报电话会议等 |

需设计 `ProviderCapabilities` 机制，根据实际接口调用反馈动态识别权限；无权访问时 Agent 必须明确提示数据不可用，严禁编造或无限重试。

#### (5) `FinancialDataProvider` Trait 与防腐层、错误处理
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
数据流防腐层：`FMP API` → `FMP DTO` → `Domain Models` → `Finance Services` → `GPUI` / `Agent Tools`。整个应用共享同一个 FMP 请求调度器，避免多窗口或并发调用刷爆配额。

FMP 常见错误（[Quickstart](https://site.financialmodelingprep.com/developer/docs/quickstart) 包含 401/429/500）及 8 类处理策略：

| 错误类型 | 处理行为 | 错误类型 | 处理行为 |
|---|---|---|---|
| Invalid API Key | 停止请求，提示更新密钥 | Server Error (5xx) | 指数退避 |
| Unauthorized Endpoint | 提示订阅权限不足 | Empty Response | 标记数据不可用 |
| Rate Limited (429) | 遵守限流，延迟或终止 | Invalid Response | 返回结构化解析错误 |
| Network Timeout | 有限次数重试 | Cancelled | 停止当前任务 |

### 3.3 Agent 内核定型：Rig 0.47.2 与 BYOK 模型配置

核查 [Rig 0.47 迁移文档](https://docs.rs/crate/rig/latest/source/MIGRATING.md)：`rig = "0.47"` 默认启用了 `cli` feature，会额外编译 Coding Agent CLI 模块，**必须关闭默认 feature**：
```toml
rig = { version = "=0.47.2", default-features = false, features = ["reqwest", "agent", "derive", "rustls"] }
```

最终保留决策：**只引入 Rig**；`genai` 不引入但保留替代可能；`Everruns`、`Pi`、`Pi Rust`、`LangGraph` 不引入；`Goose`、`Codex` 仅作源码参考。

BYOK 模型协议支持清单与分级（需在模型设置中提供“测试连接”功能，分别验证**文本生成、流式输出、Tool Calling**三项，不可默认所有 OpenAI Compatible 接口均兼容 Tool Calling）：

| 模型供应商 | 接入方式 | 优先级 |
|---|---|---|
| OpenAI | 原生 API | P0 |
| Anthropic | 原生 Messages API（`AnthropicConfig` 含 `api_key`、`base_url`、协议版本） | P0 |
| Google Gemini | 原生 API | P1 |
| DeepSeek | 对应 Provider | P1 |
| OpenRouter | 对应 Provider | P1 |
| 自定义模型 | OpenAI Compatible | P1 |
| Ollama | 本地模型接口 | P2 |

### 3.4 全部 MVP 依赖逐项审核与推荐 Cargo.toml

#### (1) GUI、Agent 与异步运行时
- [gpui-kit](https://docs.rs/crate/gpui-kit/latest) `=0.12.0`（锁定固定后端 `gpui-pre 0.3.15`，严禁再直接引入 `gpui`、`gpui-pre`、`gpui-component`、`gpui-base`、`gpui-fast`、`gpui-shell`）。
- [rig](https://docs.rs/crate/rig/latest) `=0.47.2`（关闭默认 `cli`，注意文档显示其 Workspace 用 Rust `1.95.0` 构建，最终 MSRV 需结合所有依赖与 GPUI 共同确认）。
- [tokio](https://docs.rs/tokio/latest) `1.54.1`、[tokio-util](https://docs.rs/tokio-util/latest) `0.7.20`、[futures-util](https://docs.rs/futures-util/latest) `0.3.34`、[reqwest](https://docs.rs/reqwest/latest) `0.13.5`（检查与 Rig 间接 reqwest 版本一致）。
- **Runtime 分离铁律**：GPUI Runtime 负责窗口、Render、Entity、Input；单一独立 Tokio Runtime 负责 LLM、FMP、Database、Tasks；两者通过 `mpsc`、`oneshot`、`CancellationToken` 传递强类型命令与事件，**禁止每窗口/每请求创建 Tokio Runtime，禁止在 UI 主线程执行 `block_on()`**。

跨平台官方构建环境要求（[GPUI Kit 安装文档](https://gpui-kit.com/docs/installation/)）：

| 平台 | 官方构建环境 |
|---|---|
| macOS | macOS 15+、Xcode Command Line Tools |
| Windows | Windows 10+、VS 2022 C++ Build Tools、MSVC、CMake |
| Linux | Clang、GCC、Wayland/X11、字体及系统库 |

#### (2) 序列化与金融高精度
- `serde 1.0`、`serde_json 1.0`（必须开启 `arbitrary_precision`）、`schemars 1.2`（注意各模型供应商支持的 JSON Schema 子集差异，在模型适配层裁剪兼容）、`rust_decimal 1.43`（开启 `serde` 和 `serde-with-arbitrary-precision`，避免先解析 `f64` 再转 Decimal 造成精度丢失）、`chrono 0.4`、`uuid 1.x`。

#### (3) 数据库收敛：第一版仅 SQLite
本轮进一步收敛：**暂缓 DuckDB、Polars、Arrow、Parquet、Tantivy、LanceDB，不引入 rusqlite**，第一版只保留 [sqlx](https://docs.rs/crate/sqlx/latest) `=0.9.1`（`sqlite`、`runtime-tokio`、`migrate`、`macros`）。因为 Cargo 依赖图中只能链接一个 `libsqlite3-sys` 版本，避免冲突。

#### (4) BYOK 密钥安全与日志脱敏
- [keyring](https://docs.rs/keyring/latest) `=4.2.0`（macOS Keychain / Windows Credential Manager / Linux Secret Service）+ [secrecy](https://docs.rs/secrecy/latest) `0.10.3`（减少 Debug 输出、复制和内存残留风险）。
- **严禁明文保存于**：`settings.json`、`config.toml`、`SQLite`、`Agent Session`、`Tool Logs`、`Research Reports`、`Git Repository`。SQLite 仅保存凭据引用：
```json
{
  "provider": "fmp",
  "credential_ref": "finance-terminal/fmp/default"
}
```
- Linux 无可用凭据服务时，允许用户选择仅在当前运行会话内存使用，严禁静默退回明文落盘。
- 日志与错误：[tracing](https://docs.rs/tracing/latest) `0.1.44`、[tracing-subscriber](https://docs.rs/tracing-subscriber/latest) `0.3.23`、[thiserror](https://docs.rs/thiserror/latest) `2.0`、[anyhow](https://docs.rs/anyhow/latest) `1.0`。`tracing` 必须禁止默认记录完整 HTTP Header、模型请求体和 FMP 原始返回内容。
- [rmcp](https://github.com/modelcontextprotocol/rust-sdk)（3.12.1）：移至第二阶段作为可选 Cargo Feature。

#### (5) 经过审核的根 `Cargo.toml` 模板
```toml
[workspace]
resolver = "3"
members = ["crates/*"]

[workspace.package]
edition = "2024"

[workspace.dependencies]

# Native desktop UI
gpui-kit = "=0.12.0"

# Agent runtime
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

# Serialization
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

# Error handling
thiserror = "2"
anyhow = "1"

# Logging
tracing = "0.1"
tracing-subscriber = { version = "0.3", features = [
    "fmt",
    "env-filter"
] }
```
工程铁律：**不使用 `features = ["full"]`、不使用 Git main 依赖、不引入 nightly-only 业务代码、不同时使用多个 Agent Framework**。

### 3.5 精简后的架构、目录、设置页与 18 个工具

```mermaid
flowchart TD
    D["Desktop (GPUI Kit)"] --> AS["Application Services"]
    AS --> AG["Agent (Rig Runtime · Model Configuration · Skills / Tools · Research Sessions)"]
    AS --> FN["Finance (FMP Client · Financial Models · Valuation / Indicators · Evidence / Artifacts)"]
    AG <--> FN
    AG --> INF["Infrastructure (Tokio · Reqwest · SQLx · Keyring)"]
    FN --> INF
    INF --> MAPI["Model API (BYOK)"]
    INF --> SQ["SQLite (Local State)"]
    INF --> FAPI["FMP API (BYOK)"]
```

5 Crate 精简目录 `finance-terminal/`：
```text
finance-terminal/
├── Cargo.toml
├── Cargo.lock
├── rust-toolchain.toml
├── deny.toml
├── crates/
│   ├── desktop/src/{main.rs, workspace/, settings/, charts/, agent_panel/}
│   ├── agent/src/{runtime.rs, models.rs, session.rs, events.rs, context.rs, tools/}
│   ├── finance/src/{provider.rs, fmp/{client.rs, endpoints.rs, dto.rs, error.rs}, models/, valuation/, indicators/}
│   ├── storage/{migrations/, src/}
│   └── credentials/src/
├── skills/
├── assets/
├── tests/
└── .github/workflows/
```

#### 设置页面设计原则
- 左侧分组：`General`、`AI Providers`、`Market Data`、`Agent`、`Privacy`。
- 将 AI 模型配置（OpenAI、Anthropic、Google Gemini、Custom Provider）与金融数据配置（Financial Modeling Prep Stable REST API）彻底分离。
- **解耦原则**：即使用户尚未配置大模型 API Key，也必须能独立使用 FMP 行情与财务报表功能。

#### 第一版 18 个结构化 Agent 工具（禁用通用 `call_fmp_api(url, params)`）

| Tool | 数据来源 | Tool | 数据来源 |
|---|---|---|---|
| `search_stock` | FMP | `screen_stocks` | FMP |
| `get_company_profile` | FMP | `get_stock_news` | FMP |
| `get_quote` | FMP | `compare_companies` | FMP + Rust |
| `get_historical_prices` | FMP | `calculate_dcf` | Rust |
| `get_income_statement` | FMP | `calculate_growth_rates` | Rust |
| `get_balance_sheet` | FMP | `calculate_technical_indicators` | Rust |
| `get_cash_flow_statement` | FMP | `create_chart` | GPUI Workspace |
| `get_key_metrics` | FMP | `create_research_report` | 本地 Artifact |
| `get_financial_ratios` | FMP | `update_watchlist` | SQLite |

每个工具输出必须自带溯源信息（区分最新价格、历史财务数据、模型估算和用户假设）：
```json
{
  "symbol": "AAPL",
  "metric": "revenue",
  "value": "391035000000",
  "currency": "USD",
  "period": "FY",
  "fiscal_year": 2024,
  "source": "FMP",
  "endpoint": "income-statement",
  "retrieved_at": "ISO-8601 timestamp"
}
```

### 3.6 删除或延后的 23 项依赖清单

| 依赖 | 决定 | 原因 | 依赖 | 决定 | 原因 |
|---|---|---|---|---|---|
| Pi | 删除 | Node.js 运行时 | Arrow | 延后 | 暂无跨引擎列式数据交换 |
| Goose | 删除 | 完整 Agent 应用过重 | Parquet | 延后 | 暂无海量本地行情存储 |
| Everruns | 删除 | 与 Rig 功能重叠 | Tantivy | 延后 | SQLite 搜索暂时足够 |
| genai | 删除 | 与 Rig 模型适配重叠 | LanceDB | 延后 | 第一版不做大规模 RAG |
| Longbridge SDK | 删除 | 只支持 FMP | MCP / rmcp | 延后 | 内置 Agent 直接调用工具 |
| AKShare | 删除 | Python 依赖 | ACP | 延后 | 暂不接入外部 Agent |
| Tushare SDK | 删除 | 暂无多数据源需求 | OpenTelemetry | 延后 | 单机程序使用 tracing |
| PyO3 | 删除 | Python 分发复杂 | Moka | 延后 | 初期缓存机制可以很简单 |
| QuickJS | 删除 | 暂无 JS 插件需求 | nalgebra | 延后 | 基础金融计算暂时不需要 |
| DuckDB | 延后 | 暂无大规模本地分析需求 | ndarray | 延后 | 暂无矩阵计算需求 |
| Polars | 延后 | 暂无复杂 DataFrame 需求 | chrono-tz / pulldown-cmark | 按需 | 市场时区 DST / Markdown 展示时引入 |

### 3.7 工程准入标准、验证命令与 19 项依赖验收清单

开发与 CI 工具链：`cargo-audit`（RustSec 漏洞）、`cargo-deny`（许可证/来源/漏洞）、`cargo-nextest`（测试执行）、`cargo-machete`（未使用依赖）、`cargo-udeps`（可选依赖检查）、`Clippy`、`rustfmt`。

每次调整依赖后必跑验证命令：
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
重点检查 5 条依赖链：`gpui-kit → gpui-pre`、`rig → (rig-core, rig-agent, rig-reqwest)`、`reqwest → (rustls, crypto provider)`、`sqlx → libsqlite3-sys`、`keyring → OS-specific credential store`。

#### 依赖验收清单（19 项）
- **依赖构建**
  - [ ] Cargo Workspace 依赖解析成功
  - [ ] GPUI 仅使用一个匹配版本
  - [ ] Rig 不引入不必要的 CLI
  - [ ] TLS 后端及 SQLite sys crate 无冲突
  - [ ] Cargo.lock 提交并锁定
- **跨平台验证**
  - [ ] macOS 原生构建及启动
  - [ ] Windows MSVC 构建及启动
  - [ ] Linux Wayland / X11 构建及启动
  - [ ] 系统凭据存储读写测试
- **BYOK 与金融 API**
  - [ ] OpenAI / Anthropic 流式工具调用
  - [ ] FMP API Key 验证
  - [ ] FMP 订阅权限识别
  - [ ] FMP 限流与任务取消
  - [ ] 财务数值及 null 字段正确解析
  - [ ] 日志和崩溃报告无密钥泄露
- **发布安全**
  - [ ] `cargo audit` 无未处置漏洞
  - [ ] `cargo deny` 许可证审核
  - [ ] FMP 数据展示及 AI 使用授权确认
  - [ ] 使用模拟金融数据完成 Agent 回归测试（因 FMP AI Policy 限制用于 AI 系统评估和开发，正式评估前需确认授权）

#### 第三轮最终技术栈总结与优先验证对象
- **Desktop**：Rust 2024 + GPUI Kit
- **Agent**：Rig + 自研金融领域 Harness + BYOK
- **Financial Data**：FMP Stable API + 自研 Rust Client
- **Storage**：SQLite + SQLx
- **Security**：Keyring + Secrecy + Rustls
- **Infrastructure**：Tokio + Reqwest + Serde + Tracing

> **优先验证核心链路**：`GPUI Kit + Rig + Tokio + FMP Client + SQLx + Keyring`。产品最终定义为 **Local-first、BYOK 的金融投研 IDE**——核心资产是原生研究工作区、Agent Harness、金融工具与分析体验，而非数据本身。
