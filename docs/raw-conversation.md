# 推荐投研Agent技术栈

> 我想要制作一个给agent服务的股票投研软件，想要使用rust+GPUI制作，请你推荐一些技术栈与类似的项目供我参考。以及agent内核推荐什么

我会按 Agent 原生投研终端的思路，梳理 Rust 生态、GPUI 桌面架构、金融数据基础设施，以及值得阅读源码的 Agent 内核项目。

这个方向我很看好。尤其是你选择了 **Rust + GPUI**，我认为可以把产品定位得比传统的 AI 炒股软件更进一步：

**做一个面向金融投研的 Agent-Native IDE（智能体原生投研工作站）。**

类似于 Cursor、Zed 之于软件开发，你的软件之于股票投资研究。Agent 不只是右侧的聊天助手，而是能够主动操作数据、调用分析工具、绘制图表、管理研究空间、生成研报、验证投资假设的核心执行者。

我会优先考虑本地优先（Local-first）、高性能原生 UI、可插拔 Agent 内核，以及人类和 Agent 共用的金融工具系统。

## 一、推荐的整体技术栈

如果从零开始开发，我会选择以下组合：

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

其中最值得投入精力的四个部分是 **GPUI、Agent Harness、金融数据引擎、统一 Tool System**。它们共同决定了产品的长期扩展能力。

## 二、最值得参考的开源项目

我会把参考项目分成三个方向：原生桌面应用、金融投研产品、Agent 基础设施。不要直接复刻某一个项目，而是分别吸收它们最成熟的部分。

### 1. Rust + GPUI 桌面应用

<row align=start>
  [图片：Zed editor dark theme agent panel split pane screenshot]
  <box gap=1>
    **[Zed](https://github.com/zed-industries/zed)**

    Rust / GPUI

    最重要的桌面架构参考。重点研究 Workspace、Pane、Entity、Action、快捷键系统、Agent Panel 和异步事件驱动架构。([github.com](https://github.com/zed-industries/zed))
  </box>
</row>
<divider/>
<row align=start>
  [图片：Longbridge gpui component storybook Rust desktop UI components dark theme]
  <box gap=1>
    **[GPUI Kit](https://github.com/longbridge/gpui-kit)**

    Rust / GPUI

    原 gpui-component 仓库目前已重定向至 gpui-kit。适合作为你的基础组件库，避免重复开发表格、菜单、面板和输入控件。([github.com](https://github.com/longbridge/gpui-kit))
  </box>
</row>
<divider/>
<row align=start>
  [图片：github longbridge longbridge-lite gpui shell stock portfolio desktop application screenshot]
  <box gap=1>
    **[Longbridge Lite](https://github.com/longbridge/longbridge-lite)**

    Rust / GPUI / QuickJS

    与你的技术选型高度相关的股票应用参考。其原生图表设计涉及 GPUI Path 绘制、行情缓存、交易日处理以及图表几何计算，非常值得研究。([github.com](https://github.com/longbridge/longbridge-lite), [github.com](https://github.com/longbridge/longbridge-lite/blob/main/docs/charts-implementation-plan.md))
  </box>
</row>

### 2. 股票投研与金融终端

<row align=start>
  [图片：OpenBB Workspace financial terminal stock dashboard dark mode screenshot]
  <box gap=1>
    **[OpenBB](https://github.com/OpenBB-finance/OpenBB)**

    重点参考金融数据标准化、Provider 插件架构、Widget 系统，以及如何让 Agent 获取当前工作区的数据上下文。([github.com](https://github.com/openbq-org/OpenBB))
  </box>
</row>
<divider/>
<row align=start>
  [图片：FinceptTerminal financial desktop terminal dashboard screenshot]
  <box gap=1>
    **[FinceptTerminal](https://github.com/Fincept-Corporation/FinceptTerminal)**

    重点参考金融终端的信息密度、功能模块划分、行情展示、宏观数据及多资产分析。适合用来研究产品功能。([github.com](https://github.com/Fincept-Corporation/FinceptTerminal))
  </box>
</row>
<divider/>
<row align=start>
  [图片：virattt dexter autonomous financial research agent terminal screenshot]
  <box gap=1>
    **[Dexter](https://github.com/virattt/dexter)**

    自主金融深度研究 Agent。重点学习任务规划、金融工具调用、研究结果验证和自主迭代。相比一般的多 Agent 炒股项目，它更接近你的需求。([github.com](https://github.com/virattt/dexter))
  </box>
</row>
<divider/>
<row align=start>
  [图片：AI4Finance FinRobot desktop equity research cockpit stock valuation DCF interface]
  <box gap=1>
    **[FinRobot](https://github.com/AI4Finance-Foundation/FinRobot)**

    重点参考财务建模、DCF 估值、研报生成、投资逻辑验证，以及确定性计算与 LLM 推理分离的设计思想。([ai4finance-foundation.github.io](https://ai4finance-foundation.github.io/FinRobot/))
  </box>
</row>
<divider/>
<row align=start>
  [图片：TauricResearch TradingAgents multi agent financial research architecture diagram]
  <box gap=1>
    **[TradingAgents](https://github.com/TauricResearch/TradingAgents)**

    重点参考基本面分析师、市场分析师、多空研究员、风险分析师等角色的工作流设计，不建议直接将整个框架作为产品内核。([github.com](https://github.com/TauricResearch/TradingAgents))
  </box>
</row>

其他值得收藏的项目：

| 项目 | 参考价值 |
|---|---|
| [Qlib](https://github.com/microsoft/qlib) | 量化研究、因子、机器学习 |
| [NautilusTrader](https://github.com/nautechsystems/nautilus_trader) | Rust 金融引擎、事件驱动、回测 |
| [AKShare](https://github.com/akfamily/akshare) | 中国金融数据接口 |
| [AI Hedge Fund](https://github.com/virattt/ai-hedge-fund) | 多投资风格 Agent |
| [Longbridge OpenAPI](https://github.com/longbridge/openapi) | Rust 行情 SDK |
| [Awesome Finance Agents](https://github.com/aowang-ai/awesome-finance-agents) | 金融 Agent 项目索引 |

---

## 三、Agent 内核应该选择什么？

这是整个项目最重要的技术决策。

我建议将 Agent 系统拆分成三个层次：

- **Model SDK**：负责模型调用和供应商适配。
- **Agent Harness**：负责执行循环、上下文、工具、权限、会话及任务状态。
- **Finance Skills**：负责金融领域的研究能力。

不要把这三个层次全部绑定在一个框架上。

### Agent 内核选型对比

| 项目 | 语言 | 定位 | 推荐程度 |
|---|---|---|---|
| [Rig](https://github.com/0xPlaygrounds/rig) | Rust | LLM SDK + Agent Runtime | ★★★★★ |
| [Goose](https://github.com/aaif-goose/goose) | Rust | 完整通用 Agent | ★★★★★ |
| [Codex](https://github.com/openai/codex) | Rust | 工程化 Agent Harness | ★★★★★ |
| [Pi](https://github.com/badlogic/pi-mono) | TypeScript | 极简可扩展 Harness | ★★★★★ |
| [Zed](https://github.com/zed-industries/zed) | Rust | Agent 与原生 GUI 集成 | ★★★★★ |
| [LangGraph](https://github.com/langchain-ai/langgraph) | Python / JS | 状态图与工作流 | ★★★☆☆ |

### 方案 A：Rig + 自研 Harness（首选）

Rig 是我最推荐你直接引入的 Rust Agent 库。

它已经提供了多模型适配、流式输出、Tool Calling、Agent Hooks、会话管理及向量数据库集成等能力，并且具有较为模块化的 crate 设计。([github.com](https://github.com/0xplaygrounds/rig), [github.com](https://github.com/0xPlaygrounds/rig/blob/main/README.md))

但是，你应该自己掌控上层 Harness。

<card gap=2>
  <svg viewBox="0 0 340 284" width="100%">
    <rect x="22" y="8" width="296" height="42" rx="7" fill="#64748b" fillOpacity=".13" stroke="#64748b"/>
    <text x="170" y="25" fontSize="12" fontWeight="600" fill="currentColor" textAnchor="middle">Finance Research Application</text>
    <text x="170" y="39" fontSize="10" fill="currentColor" textAnchor="middle">GPUI Desktop / CLI / API</text>
    <path d="M170 50 V65" stroke="currentColor" opacity=".5"/>
    <rect x="22" y="65" width="296" height="111" rx="8" fill="#0d9488" fillOpacity=".08" stroke="#0d9488"/>
    <text x="170" y="84" fontSize="13" fontWeight="600" textAnchor="middle" fill="#0d9488">Custom Agent Harness</text>
    {#each ["Session & Context","Agent Loop","Tool Registry","Permission & Budget","Task Scheduler","Artifacts & Evidence"] as item,i}
      <rect x={32+i%2*140} y={94+Math.floor(i/2)*25} width="136" height="21" rx="4" fill="#0d9488" fillOpacity=".12"/>
      <text x={100+i%2*140} y={108+Math.floor(i/2)*25} fontSize="9.5" fill="currentColor" textAnchor="middle">{item}</text>
    {/each}
    <path d="M170 176 V186 H94 V197 M170 186 H246 V197" stroke="currentColor" strokeOpacity=".5" fill="none"/>
    <rect x="22" y="197" width="144" height="36" rx="6" fill="#6366f1" fillOpacity=".12" stroke="#818cf8"/>
    <text x="94" y="219" fontSize="12" fontWeight="600" fill="currentColor" textAnchor="middle">Rig / LLM SDK</text>
    <rect x="174" y="197" width="144" height="36" rx="6" fill="#d97706" fillOpacity=".10" stroke="#d97706"/>
    <text x="246" y="219" fontSize="12" fontWeight="600" fill="currentColor" textAnchor="middle">Financial Tools / MCP</text>
    <path d="M94 233 V245 M246 233 V245" stroke="currentColor" strokeOpacity=".5"/>
    <rect x="22" y="245" width="144" height="31" rx="5" fill="#64748b" fillOpacity=".10"/>
    <rect x="174" y="245" width="144" height="31" rx="5" fill="#64748b" fillOpacity=".10"/>
    <text x="94" y="264" fontSize="10" textAnchor="middle" fill="currentColor">Model Providers</text>
    <text x="246" y="264" fontSize="10" textAnchor="middle" fill="currentColor">Data & Compute Engine</text>
  </svg>
  <caption>绿色区域是建议你自主掌控的 Agent Harness，也是产品核心资产。</caption>
</card>

Rig 负责解决通用 LLM 工程问题，而你自己负责金融研究过程如何执行。

需要注意 Rig 目前仍处于 pre-1.0 阶段，API 可能存在破坏性更新，建议增加内部适配层并锁定依赖版本。

### 方案 B：Goose 作为完整 Agent 基础

如果你不希望从零编写 Agent Runtime，可以研究 Goose。

Goose 采用 Rust 开发，具有完整的 Agent 执行系统和扩展机制，并且支持 MCP。([github.com](https://github.com/aaif-goose/goose))

值得学习的设计包括工具扩展、模型抽象、权限控制、上下文压缩、会话恢复及 Agent 任务执行。

不过 Goose 是通用 Agent 产品，直接 Fork 会引入不少与你的投研业务无关的能力。

**适合借鉴架构，或者经过评估后复用部分模块。**

### 方案 C：参考 Codex + Pi，自研轻量 Rust Agent 内核

如果你的目标是长期维护一款商业级投研软件，我尤其建议阅读 Codex 和 Pi 的源码。

Codex 更适合学习生产级 Agent 的工程实现，而 Pi 更适合学习如何设计简洁的 Agent Loop。

我会将它们的设计思想结合起来：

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

如果未来 Rig 无法满足你的需求，也可以在不改变上层业务的情况下逐渐替换掉它。

---

## 四、整体系统架构设计

<card gap=2>
  <svg viewBox="0 0 350 435" width="100%">
    <rect x="5" y="5" width="340" height="75" rx="8" fill="#64748b" fillOpacity=".07" stroke="#94a3b8"/>
    <text x="175" y="22" fontSize="12" fontWeight="600" textAnchor="middle" fill="currentColor">GPUI Workspace</text>
    {#each ["Watchlist","Charts","Documents","Agent Panel"] as t,i}
      <rect x={12+i*83} y="36" width="77" height="29" rx="4" fill="#64748b" fillOpacity=".12"/>
      <text x={50.5+i*83} y="54" textAnchor="middle" fontSize="9" fill="currentColor">{t}</text>
    {/each}
    <path d="M175 80 V94" stroke="currentColor" opacity=".5"/>
    <rect x="5" y="94" width="340" height="35" rx="6" fill="#6366f1" fillOpacity=".13" stroke="#818cf8"/>
    <text x="175" y="115" textAnchor="middle" fontSize="11" fontWeight="600" fill="currentColor">Application Commands / Domain Events</text>
    <path d="M175 129 V143" stroke="currentColor" opacity=".5"/>
    <rect x="5" y="143" width="165" height="99" rx="7" fill="#0d9488" fillOpacity=".09" stroke="#0d9488"/>
    <text x="87" y="163" textAnchor="middle" fontSize="12" fontWeight="600" fill="#0d9488">Agent Runtime</text>
    {#each ["LLM / Context","Research Planning","Session / Task State","Skills / Subagents"] as t,i}
      <text x="87" y={181+i*15} textAnchor="middle" fontSize="10" fill="currentColor">{t}</text>
    {/each}
    <rect x="180" y="143" width="165" height="99" rx="7" fill="#d97706" fillOpacity=".08" stroke="#d97706"/>
    <text x="262" y="163" textAnchor="middle" fontSize="12" fontWeight="600" fill="#d97706">Finance Engine</text>
    {#each ["Market Data","Fundamentals / Valuation","Indicators / Factors","Portfolio / Risk"] as t,i}
      <text x="262" y={181+i*15} textAnchor="middle" fontSize="10" fill="currentColor">{t}</text>
    {/each}
    <path d="M170 195 H180 M87 242 V255 M262 242 V255" stroke="currentColor" strokeOpacity=".5"/>
    <rect x="5" y="255" width="340" height="44" rx="6" fill="#6366f1" fillOpacity=".10" stroke="#818cf8"/>
    <text x="175" y="273" textAnchor="middle" fontSize="12" fontWeight="600" fill="currentColor">Unified Tool Registry</text>
    <text x="175" y="289" textAnchor="middle" fontSize="10" fill="currentColor">Native Tools · MCP · Python Worker</text>
    <path d="M175 299 V311 H60 V322 M175 311 V322 M175 311 H290 V322" stroke="currentColor" strokeOpacity=".5" fill="none"/>
    {#each [["SQLite","App State"],["DuckDB","Analytics"],["Tantivy","Search"]] as t,i}
      <rect x={5+i*115} y="322" width="110" height="47" rx="6" fill="#64748b" fillOpacity=".10" stroke="#94a3b8"/>
      <text x={60+i*115} y="340" textAnchor="middle" fontSize="11" fontWeight="600" fill="currentColor">{t[0]}</text>
      <text x={60+i*115} y="355" textAnchor="middle" fontSize="9" fill="currentColor">{t[1]}</text>
    {/each}
    <path d="M60 369 V380 H290 V369 M175 369 V391" stroke="currentColor" strokeOpacity=".4" fill="none"/>
    <rect x="5" y="391" width="340" height="36" rx="6" fill="#64748b" fillOpacity=".10" stroke="#94a3b8"/>
    <text x="175" y="413" fontSize="10.5" textAnchor="middle" fill="currentColor">Market APIs / Filings / News / Parquet</text>
  </svg>
</card>

最关键的架构原则是：**人类通过 UI 操作软件，Agent 通过 Tool 操作软件，两者共享同一套底层业务服务。**

例如，人类可以在 K 线图上添加均线，Agent 也可以调用 `add_indicator` 添加均线。人类可以创建股票对比表，Agent 也可以直接调用工具创建表格。

而不是让 Agent 通过模拟鼠标点击来操作你自己的软件。

## 五、产品 UI 应该如何设计？

我建议采用类似 Zed 的 Workspace 架构，而不是传统行情软件的固定页面架构。

<card gap=2>
  <svg viewBox="0 0 680 415" width="100%">
    <rect width="680" height="415" rx="9" fill="#111820"/>
    <rect width="680" height="30" rx="9" fill="#1d2630"/>
    <circle cx="14" cy="15" r="4" fill="#e47774"/><circle cx="27" cy="15" r="4" fill="#e5b95f"/><circle cx="40" cy="15" r="4" fill="#69b899"/>
    <text x="340" y="19" fill="#aebac8" fontSize="10" textAnchor="middle">ALPHA — Research Workspace</text>
    <rect x="0" y="30" width="29" height="365" fill="#141d26"/>
    {#each ["⌕","▤","◫","◇","⚙"] as t,i}
      <text x="14" y={57+i*33} fontSize="15" fill={i===1?"#79c4e8":"#738294"} textAnchor="middle">{t}</text>
    {/each}
    <rect x="29" y="30" width="124" height="365" fill="#17212b"/>
    <text x="39" y="49" fill="#abb9c9" fontSize="9" fontWeight="bold">WATCHLIST</text>
    {#each [["NVDA","2.31%"],["AAPL","0.84%"],["MSFT","0.52%"],["TSLA","−1.25%"],["AMD","1.67%"],["GOOGL","0.38%"]] as t,i}
      {#if i===0}<rect x="30" y={57+i*20} width="122" height="19" fill="#293b49"/>{/if}
      <text x="39" y={70+i*20} fill="#e1e7ed" fontSize="9">{t[0]}</text>
      <text x="144" y={70+i*20} fill={i===3?"#df8582":"#6acbb0"} fontSize="8.5" textAnchor="end">{t[1]}</text>
    {/each}
    <text x="39" y="202" fontSize="9" fontWeight="bold" fill="#abb9c9">RESEARCH</text>
    {#each ["⌄ Semiconductor","   NVDA Thesis","   Earnings Review","   Peer Comparison","⌄ Portfolio","   Risk Analysis"] as t,i}
      <text x="39" y={222+i*19} fontSize="8.5" fill="#9cabbc">{t}</text>
    {/each}
    <rect x="153" y="30" width="326" height="29" fill="#202b36"/>
    <rect x="153" y="30" width="98" height="28" fill="#111820"/>
    <rect x="153" y="30" width="98" height="2" fill="#6cb7e3"/>
    <text x="166" y="48" fill="#e7eaf1" fontSize="10">NVDA · Chart</text>
    <text x="263" y="48" fill="#8e9fae" fontSize="9">Financials</text>
    <text x="341" y="48" fill="#8e9fae" fontSize="9">Research.md</text>
    <text x="168" y="81" fill="#e6eaf0" fontSize="15" fontWeight="bold">NVIDIA</text>
    <text x="168" y="101" fill="#86cdb6" fontSize="12">NVDA · NASDAQ</text>
    <text x="465" y="79" fill="#91a4b5" fontSize="8" textAnchor="end">1D　1W　1M　1Y</text>
    {#each [0,1,2,3,4] as i}<line x1="168" x2="466" y1={113+i*29} y2={113+i*29} stroke="#26333e"/>{/each}
    {#each [155,164,159,151,173,180,166,158,151,168,155,146,153,137,142,125,132,117,128,111,101,116,98,104,94,103,90] as y,i}
      <line x1={176+i*10.5} x2={176+i*10.5} y1={y+18-(i%3)*5} y2={y+41+(i%4)*3} stroke={i%4===1?"#dd777c":"#57bd9d"}/>
      <rect x={173+i*10.5} y={y+23} width="6" height={9+i%5} fill={i%4===1?"#dd777c":"#57bd9d"}/>
      <rect x={173+i*10.5} y={258-(12+i*17%25)} width="6" height={12+i*17%25} fill={i%4===1?"#77454e":"#32685c"}/>
    {/each}
    <path d="M175 203 Q213 202 249 187 T325 168 T400 142 T455 132" fill="none" stroke="#d7ad64" strokeWidth="1.3"/>
    <rect x="153" y="270" width="326" height="26" fill="#202b36"/>
    <text x="165" y="286" fill="#c4ceda" fontSize="9">Financials　　Valuation　　Evidence</text>
    {#each [["Revenue","FY 2024","FY 2025"],["Gross Margin","—","—"],["Operating Income","—","—"],["Free Cash Flow","—","—"]] as t,i}
      <text x="166" y={313+i*21} fontSize="9" fill="#adbdcc">{t[0]}</text>
      <text x="362" y={313+i*21} fontSize="9" textAnchor="end" fill="#adbdcc">{t[1]}</text>
      <text x="464" y={313+i*21} fontSize="9" textAnchor="end" fill="#adbdcc">{t[2]}</text>
      <line x1="165" x2="467" y1={320+i*21} y2={320+i*21} stroke="#26333e"/>
    {/each}
    <rect x="479" y="30" width="201" height="365" fill="#19232d"/>
    <text x="491" y="48" fill="#d4dee8" fontSize="10" fontWeight="bold">✧ RESEARCH AGENT</text>
    <rect x="490" y="60" width="178" height="42" rx="5" fill="#2b3948"/>
    <text x="499" y="76" fill="#e1e7ef" fontSize="9">Analyze NVIDIA's valuation</text>
    <text x="499" y="90" fill="#e1e7ef" fontSize="9">relative to its peers.</text>
    <text x="491" y="121" fill="#9bb4c9" fontSize="9">Research plan</text>
    {#each ["Fetch financial statements","Analyze revenue segments","Calculate valuation multiples","Compare with industry peers","Generate research memo"] as t,i}
      <text x="492" y={140+i*19} fill={i<3?"#72c4a9":"#7c8b9c"} fontSize="9">{i<3?"✓":i===3?"◉":"○"}</text>
      <text x="505" y={140+i*19} fill="#c1cfdd" fontSize="8.5">{t}</text>
    {/each}
    <rect x="490" y="233" width="178" height="45" rx="4" fill="#111820" stroke="#354554"/>
    <text x="498" y="249" fill="#80b5dc" fontSize="9">Tool: compare_valuation</text>
    <text x="498" y="264" fill="#8498aa" fontSize="8">NVDA, AMD, AVGO · 3 results</text>
    <text x="491" y="303" fontSize="9" fill="#aabacb">Artifacts</text>
    <rect x="490" y="311" width="178" height="24" rx="4" fill="#263747"/>
    <text x="499" y="327" fill="#c7d9ea" fontSize="9">▤　Peer comparison.table</text>
    <rect x="490" y="346" width="178" height="41" rx="5" fill="#111820" stroke="#3d5264"/>
    <text x="498" y="362" fill="#75899c" fontSize="9">Ask anything about this stock...</text>
    <text x="498" y="379" fill="#94a7b9" fontSize="8">+ Context　　Agent　　↑</text>
    <rect x="0" y="395" width="680" height="20" rx="3" fill="#202e3b"/>
    <text x="10" y="408" fontSize="8" fill="#7dc4ac">● Market Data Connected</text>
    <text x="340" y="408" textAnchor="middle" fontSize="8" fill="#a9b9c7">Local Workspace</text>
    <text x="670" y="408" textAnchor="end" fontSize="8" fill="#a9b9c7">1 Active Agent</text>
  </svg>
  <caption>产品界面概念稿：左侧研究资源，中间金融工作区，右侧 Agent 执行面板。行情涨跌与内容仅为界面示意，并非实时数据。</caption>
</card>

我希望这个软件最终不仅仅有 K 线、新闻、财务数据等页面，而是提供可自由组合的研究对象：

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

Agent 生成的内容也不应该只是 Markdown 聊天消息，而应该是持久化的、能够重新编辑和计算的 Artifact。

---

## 六、Agent 工具系统应该如何设计？

如果你真正想做一个为 Agent 服务的软件，Tool 的设计甚至比 UI 更重要。

建议第一版实现以下工具：

| 分类 | Tool |
|---|---|
| 行情 | `get_quote` |
| 历史数据 | `get_candles` |
| 财务 | `get_financial_statements` |
| 公告 | `search_filings` |
| 新闻 | `search_news` |
| 估值 | `calculate_dcf` |
| 同行业比较 | `compare_companies` |
| 技术指标 | `calculate_indicators` |
| 选股 | `screen_stocks` |
| 数据查询 | `query_financial_data` |
| 图表 | `create_chart` |
| 工作区 | `open_workspace_item` |
| 自选股 | `update_watchlist` |
| 研报 | `create_research_report` |
| 证据管理 | `attach_evidence` |
| 代码执行 | `execute_python` |

工具在 Rust 内部使用强类型定义，例如：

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

再通过统一的 Tool Registry 注册，同时提供内部调用和外部 MCP 调用。

推荐使用官方 Rust MCP SDK：[rmcp](https://github.com/modelcontextprotocol/rust-sdk)。它同时支持 MCP Client 和 MCP Server。([github.com](https://github.com/modelcontextprotocol/rust-sdk))

### MCP 和 ACP 应该同时支持

两者解决的是不同的问题。

<card gap=2>
  <svg viewBox="0 0 340 218" width="100%">
    <rect x="25" y="8" width="290" height="37" rx="7" fill="#64748b" fillOpacity=".12" stroke="#94a3b8"/>
    <text x="170" y="23" fontSize="11" fontWeight="600" textAnchor="middle" fill="currentColor">External Agent</text>
    <text x="170" y="36" fontSize="9" textAnchor="middle" fill="currentColor">Claude / Codex / Custom Agent</text>
    <path d="M170 45 V55 H85 V80 M170 55 H255 V80" stroke="currentColor" opacity=".5" fill="none"/>
    <rect x="28" y="60" width="114" height="30" rx="5" fill="#6366f1" fillOpacity=".12" stroke="#818cf8"/>
    <text x="85" y="79" fill="currentColor" textAnchor="middle" fontSize="12" fontWeight="600">ACP</text>
    <rect x="198" y="60" width="114" height="30" rx="5" fill="#0d9488" fillOpacity=".12" stroke="#0d9488"/>
    <text x="255" y="79" fill="currentColor" textAnchor="middle" fontSize="12" fontWeight="600">MCP</text>
    <path d="M85 90 V104 M255 90 V104" stroke="currentColor" opacity=".5"/>
    <rect x="8" y="104" width="154" height="44" rx="6" fill="#64748b" fillOpacity=".08" stroke="#94a3b8"/>
    <text x="85" y="122" fontSize="11" fill="currentColor" textAnchor="middle">GPUI Agent Client</text>
    <text x="85" y="137" fontSize="9" fill="currentColor" textAnchor="middle">Session / Events / UI</text>
    <rect x="178" y="104" width="154" height="44" rx="6" fill="#64748b" fillOpacity=".08" stroke="#94a3b8"/>
    <text x="255" y="122" fontSize="11" fill="currentColor" textAnchor="middle">Finance MCP Server</text>
    <text x="255" y="137" fontSize="9" fill="currentColor" textAnchor="middle">Tools / Data / Analysis</text>
    <path d="M85 148 V160 H170 V172 M255 148 V160 H170" stroke="currentColor" opacity=".5" fill="none"/>
    <rect x="25" y="172" width="290" height="37" rx="6" fill="#0d9488" fillOpacity=".08" stroke="#0d9488"/>
    <text x="170" y="194" fontSize="12" fontWeight="600" textAnchor="middle" fill="currentColor">Financial Research Workspace</text>
  </svg>
</card>

**MCP** 让外部 Agent 使用你的金融数据和工具。

**[ACP（Agent Client Protocol）](https://github.com/agentclientprotocol/agent-client-protocol)** 则可以让你的软件成为外部 Agent 的交互宿主，前提是对应 Agent 提供兼容实现或适配器。([github.com](https://github.com/agentclientprotocol/agent-client-protocol))

这样，即使用户不使用你自带的 Agent，你的金融投研软件也可以作为其他 Agent 的专业工具平台。

这个设计很符合你的产品定位。

## 七、金融数据引擎

### 数据源推荐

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

不建议让每个 Agent Tool 单独调用不同的数据供应商。应该先统一实现 Data Provider Trait。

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

然后实现不同的数据源 Adapter。

数据引擎应当统一处理复权、股票代码、交易日历、币种、时区、财报周期、数据缓存和来源追踪。

尤其需要注意金融数据的授权问题。API 能够获取数据，不代表可以将数据重新分发给商业软件用户。

### 本地存储设计

<box border radius="lg" padding=3 gap=3>
  <row align=start>
    <icon name="database" size="3xl" color="secondary"/>
    <box flex=1 gap=1>
      **SQLite**
      <caption>用户状态、会话、任务、自选股、研究笔记、工具执行日志</caption>
    </box>
  </row>
  <divider/>
  <row align=start>
    <icon name="chart-no-axes-combined" size="3xl" color="secondary"/>
    <box flex=1 gap=1>
      **DuckDB + Parquet**
      <caption>历史行情、财务数据、因子计算、选股与分析型 SQL</caption>
    </box>
  </row>
  <divider/>
  <row align=start>
    <icon name="search" size="3xl" color="secondary"/>
    <box flex=1 gap=1>
      **Tantivy**
      <caption>财报、公告、新闻、研究笔记的全文检索</caption>
    </box>
  </row>
  <divider/>
  <row align=start>
    <icon name="network" size="3xl" color="secondary"/>
    <box flex=1 gap=1>
      **LanceDB（后期引入）**
      <caption>文档向量、语义检索、历史研究知识召回</caption>
    </box>
  </row>
</box>

第一版甚至只需要 SQLite + DuckDB，不必急于引入全部数据库。

另外，Python 代码执行建议采用独立 Worker 进程，而不是直接将任意 Agent 生成的 Python 代码放入 GUI 主进程中运行。PyO3 可以作为受信任计算模块的集成方式，但它本身不是安全沙箱。

---

## 八、Agent 内核的核心设计

我不建议你第一版就实现十几个互相聊天的 Agent。

应该先做一个足够强的通用 Research Agent，然后给它不同的 Skills，必要时才动态生成 Subagent。

<card gap=2>
  <svg viewBox="0 0 340 325" width="100%">
    <rect x="97" y="7" width="146" height="35" rx="7" fill="#6366f1" fillOpacity=".13" stroke="#818cf8"/>
    <text x="170" y="29" fontSize="12" textAnchor="middle" fill="currentColor">Research Request</text>
    <path d="M170 42 V56" stroke="currentColor" opacity=".5"/>
    <rect x="65" y="56" width="210" height="45" rx="7" fill="#0d9488" fillOpacity=".1" stroke="#0d9488"/>
    <text x="170" y="75" fontSize="12" textAnchor="middle" fill="currentColor" fontWeight="600">Research Agent</text>
    <text x="170" y="90" fontSize="10" textAnchor="middle" fill="currentColor">Plan · Context · Budget</text>
    <path d="M170 101 V117 H56 V130 M170 117 V130 M170 117 H284 V130" stroke="currentColor" opacity=".5" fill="none"/>
    {#each [["Fundamental","Analysis"],["Technical","Analysis"],["News &","Filings"]] as t,i}
      <rect x={5+i*114} y="130" width="102" height="48" rx="6" fill="#64748b" fillOpacity=".10" stroke="#94a3b8"/>
      <text x={56+i*114} y="150" fontSize="10" textAnchor="middle" fill="currentColor">{t[0]}</text>
      <text x={56+i*114} y="164" fontSize="10" textAnchor="middle" fill="currentColor">{t[1]}</text>
    {/each}
    <path d="M56 178 V191 H284 V178 M170 178 V203" stroke="currentColor" opacity=".5" fill="none"/>
    <rect x="65" y="203" width="210" height="44" rx="6" fill="#d97706" fillOpacity=".09" stroke="#d97706"/>
    <text x="170" y="222" fontSize="12" fontWeight="600" textAnchor="middle" fill="currentColor">Evidence Verification</text>
    <text x="170" y="237" fontSize="9" textAnchor="middle" fill="currentColor">Source · Accuracy · Consistency</text>
    <path d="M170 247 V266" stroke="currentColor" opacity=".5"/>
    <rect x="65" y="266" width="210" height="45" rx="6" fill="#0d9488" fillOpacity=".10" stroke="#0d9488"/>
    <text x="170" y="285" fontSize="12" fontWeight="600" textAnchor="middle" fill="currentColor">Research Artifacts</text>
    <text x="170" y="300" fontSize="10" textAnchor="middle" fill="currentColor">Reports · Charts · Tables</text>
    <path d="M275 225 H328 V78 H275" fill="none" stroke="#d97706" strokeDasharray="4 3"/>
    <path d="M281 74 L275 78 L281 82" fill="none" stroke="#d97706"/>
    <text x="318" y="195" fontSize="9" fill="#d97706" transform="rotate(-90 318 195)">Retry if insufficient evidence</text>
  </svg>
</card>

### Skills 系统

可以采用类似 Coding Agent 的 `SKILL.md` 机制。

```text
skills/
├── fundamental-analysis/
│   └── SKILL.md
├── technical-analysis/
│   └── SKILL.md
├── dcf-valuation/
│   └── SKILL.md
├── earnings-analysis/
│   └── SKILL.md
├── sector-research/
│   └── SKILL.md
├── portfolio-analysis/
│   └── SKILL.md
└── investment-memo/
    └── SKILL.md
```

用户未来也可以自己添加新的投研方法，例如价值投资分析、财报超预期分析、行业景气度分析、成长股筛选等。

### Agent Event 系统

GPUI 不应该直接等待 Agent 完成，而应该订阅 Agent 的事件流。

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

通过 Tokio Channel 将事件发送到 GPUI，再由 GPUI 更新对应 Entity。

事件记录还能用于会话回放、失败恢复、工具调试、成本统计及 Agent 评估。

**金融 Agent 需要能够被审计，而不仅仅是能够回答问题。**

例如一份研报里的营收数据，应该可以点击查看原始财报、报告期、计算公式、数据供应商和获取时间。这类证据链比增加更多 Agent 角色更有价值。

---

## 九、Rust Cargo Workspace 项目结构

我建议使用 Monorepo + Cargo Workspace。

```text
alpha-terminal/
├── apps/
│   ├── desktop/              # GPUI desktop
│   ├── cli/                  # Headless research CLI
│   └── mcp-server/           # External agent access
│
├── crates/
│   ├── ui/                   # Shared UI components
│   ├── workspace/            # Tabs, panes, dock
│   ├── charting/             # Native financial charts
│   │
│   ├── agent-core/           # Agent loop
│   ├── agent-session/        # History and context
│   ├── agent-tools/          # Tool registry
│   ├── agent-skills/         # Skill loader
│   ├── agent-providers/      # Rig adapter
│   ├── agent-acp/            # External agent protocol
│   │
│   ├── finance-core/         # Financial domain models
│   ├── market-data/          # Market data service
│   ├── fundamentals/         # Financial statements
│   ├── indicators/           # Technical indicators
│   ├── valuation/            # DCF, multiples
│   ├── portfolio/            # Portfolio analysis
│   │
│   ├── provider-longbridge/
│   ├── provider-edgar/
│   ├── provider-akshare/
│   │
│   ├── storage/
│   ├── search/
│   ├── artifacts/
│   └── telemetry/
│
├── workers/
│   └── python/
├── skills/
├── migrations/
├── assets/
└── Cargo.toml
```

这是目标架构，不需要第一天就创建所有 crate。早期可以合并成 desktop、agent、finance、storage、protocol 五个模块，随着功能增长再拆分。

## 十、开发路线图

{@body const phases=[{name:"Phase 1 · 基础投研终端",items:["GPUI Workspace 和 Dock","行情、自选股和原生 K 线","SQLite + DuckDB","第一个行情 Data Provider"]},{name:"Phase 2 · Agent 内核",items:["Rig 模型适配","Agent Loop 与 Tool Registry","流式 Agent Panel","会话持久化、取消任务和预算控制"]},{name:"Phase 3 · 深度投研",items:["财报与公告检索","估值计算和同行比较","Skills 系统","结构化研报、图表及证据链"]},{name:"Phase 4 · Agent 平台化",items:["MCP Server 与 Client","ACP 外部 Agent 接入","Python 沙箱 Worker","定时研究、Subagent 与任务调度"]}]}
{@body const [done,setDone]=DIL.useState({})}
<card gap=3>
  <row align=center>
    <title size="md">MVP 开发清单</title>
    <spacer/>
    <caption>{Object.values(done).filter(Boolean).length} / 16</caption>
  </row>
  <box height={5} background="surface-tertiary" radius="full" clip>
    <box height={5} background="#0d9488" width={`${Object.values(done).filter(Boolean).length/16*100}%`} radius="full"/>
  </box>
  {#each phases as phase,i}
    <box gap=2>
      **{phase.name}**
      {#each phase.items as item,j}
        <checkbox key={`${i}-${j}`} checked={!!done[`${i}-${j}`]} onChange={v=>setDone(old=>({...old,[`${i}-${j}`]:v}))} lineThrough={!!done[`${i}-${j}`]}>{item}</checkbox>
      {/each}
    </box>
    {#if i<3}<divider/>{/if}
  {/each}
</card>

第一版我建议不做自动实盘交易、复杂的多 Agent 辩论、分布式服务、完整量化回测平台和自研本地大模型推理引擎。先跑通一个真正有用的投研闭环，再扩展。

---

## 十一、最终技术选型

如果由我来启动这个项目，我会将技术栈收敛为：

```yaml
Language: Rust
UI: GPUI + GPUI Kit
Architecture: Local-first + Event-driven

Agent:
  Model SDK: Rig
  Harness: Custom Rust Runtime
  Skills: Markdown-based
  Tool Protocol: MCP / rmcp
  Agent Protocol: ACP

Data:
  Application DB: SQLite + SQLx
  Analytics DB: DuckDB
  Compute: Polars
  Storage Format: Parquet
  Search: Tantivy

Finance:
  Market Data: Longbridge / Custom Providers
  Filings: SEC EDGAR
  Quantitative Compute: Rust + Python Worker

Infrastructure:
  Async Runtime: Tokio
  Serialization: Serde
  Schema: Schemars
  Telemetry: tracing + OpenTelemetry
```

源码阅读优先级则是：

**Zed → Longbridge Lite → Rig → Pi → Goose → Codex → Dexter → OpenBB。**

这里我默认你准备做一款本地优先、以投研而非自动交易为主的桌面软件。上述选型基于公开仓库及项目文档，我没有实际编译这些项目或测试它们之间的版本兼容性；正式立项前需要验证 GPUI 依赖版本、开源许可证及金融数据授权。

## 十二、我认为这个产品最大的机会

传统金融软件是 Data-first，很多 AI 金融软件是 Chat-first，而你可以做成 **Agent-first**。

<grid columns={3} gap={2}>
  <grid-item>
    <box border radius="lg" padding=2 gap=1>
      **Data-first**
      <caption>Bloomberg / Wind</caption>
      <svg viewBox="0 0 100 76" width="100%">
        {#each [0,1,2] as i}
          {#each [0,1,2] as j}
            <rect x={5+j*31} y={5+i*23} width="27" height="19" rx="2" fill="#64748b" fillOpacity=".16" stroke="#94a3b8"/>
            <path d={`M${9+j*31} ${19+i*23} l5 -4 l4 2 l6 -7`} stroke="#0d9488" fill="none"/>
          {/each}
        {/each}
      </svg>
      <text size="sm">人找数据</text>
    </box>
  </grid-item>
  <grid-item>
    <box border radius="lg" padding=2 gap=1>
      **Chat-first**
      <caption>AI 金融助手</caption>
      <svg viewBox="0 0 100 76" width="100%">
        <rect x="30" y="5" width="65" height="16" rx="5" fill="#6366f1" fillOpacity=".2"/>
        <rect x="5" y="27" width="77" height="25" rx="5" fill="#64748b" fillOpacity=".15"/>
        <path d="M12 35 H73 M12 41 H65 M12 46 H50" stroke="#94a3b8"/>
        <rect x="5" y="59" width="90" height="13" rx="4" fill="none" stroke="#94a3b8"/>
      </svg>
      <text size="sm">人问 AI</text>
    </box>
  </grid-item>
  <grid-item>
    <box border radius="lg" padding=2 gap=1>
      **Agent-first**
      <caption>你的投研终端</caption>
      <svg viewBox="0 0 100 76" width="100%">
        <path d="M50 18 L20 52 M50 18 L50 52 M50 18 L80 52" stroke="#0d9488" fill="none" strokeDasharray="3 2"/>
        <rect x="24" y="3" width="52" height="24" rx="5" fill="#0d9488" fillOpacity=".15" stroke="#0d9488"/>
        <text x="50" y="18" textAnchor="middle" fill="#0d9488" fontSize="10">Agent</text>
        {#each ["Data","Calc","Docs"] as t,i}
          <rect x={5+i*31} y="49" width="28" height="22" rx="3" fill="#64748b" fillOpacity=".12" stroke="#94a3b8"/>
          <text x={19+i*31} y="62" textAnchor="middle" fontSize="8" fill="currentColor">{t}</text>
        {/each}
      </svg>
      <text size="sm">Agent 执行研究</text>
    </box>
  </grid-item>
</grid>

你真正的竞争壁垒不一定是模型，也不一定是 K 线图，而是：

**一套让 Agent 能够理解、访问、计算、操作、验证金融信息的完整环境。**

就像 Coding Agent 需要文件系统、终端、编译器和测试工具一样，金融 Agent 也需要属于自己的数据系统、金融计算引擎、研究工作区和验证机制。

我会把这个项目定义为 **Zed + OpenBB + Dexter + Rust Agent Harness**。这比做一个带 AI 聊天框的 Bloomberg 仿制品更有想象空间。

-----

> 请你好好研究每个依赖。Pi真的合适吗？毕竟是想要做一个rust应用

我会重新按“是否能作为 Rust 原生依赖直接集成”来筛选，而不是把源码参考、外部进程和真正的 Rust 库混在一起。重点核查 Agent 内核的 API、成熟度、许可证和集成成本，以及 GPUI 相关依赖的兼容性。

你提出的质疑很有必要。重新检查这些项目的源码结构、Cargo 依赖和公开 API 后，我会调整上一轮的推荐，尤其是 Agent 内核部分。

**如果你的目标是开发一个真正的 Rust 原生桌面应用，我不推荐将 Pi 作为内置 Agent 内核，也不推荐直接 Fork 完整的 Goose 或 Codex。**

需要区分三个概念：

- **直接依赖**：通过 Cargo 引入，在 Rust 进程内调用。
- **协议集成**：通过 ACP、RPC、HTTP 等协议调用独立 Agent 进程。
- **源码参考**：学习其设计，不引入其运行时和依赖。

上一轮我没有充分区分这三类，容易让技术选型变得过于复杂。

# 一、重新审视 Pi：真的适合吗？

## Pi 原版

项目：[earendil-works/pi](https://github.com/earendil-works/pi)（原 badlogic/pi-mono）

| 属性 | 实际情况 |
|---|---|
| 实现语言 | TypeScript |
| 运行时 | Node.js 22.19+ |
| 许可证 | MIT |
| Agent SDK | TypeScript SDK |
| 外部调用 | RPC、JSON、CLI |
| 原生 Rust 库 | 不提供 |
| 内置权限隔离 | 不提供完整的权限隔离系统 |

Pi 本质上是一套 TypeScript Agent 工具链，包含模型适配、Agent Loop、持久化运行时、终端 UI 和 Coding Agent 等模块。它确实支持 SDK 和 RPC 集成，但不意味着适合直接嵌入 Rust 应用。([github.com](https://github.com/earendil-works/pi), [upd.dev](https://upd.dev/badlogic/pi-mono/src/branch/main/README.md))

如果选择 Pi，你的架构就会变成：

<card gap={2}>
  <svg viewBox="0 0 340 196" width="100%">
    <rect x="24" y="5" width="292" height="45" rx="6" fill="#64748b" fillOpacity=".10" stroke="#94a3b8"/>
    <text x="170" y="24" fontSize="12" fontWeight="600" fill="currentColor" textAnchor="middle">GPUI Application</text>
    <text x="170" y="38" fontSize="10" fill="currentColor" textAnchor="middle">Rust</text>
    <path d="M170 50 V83" stroke="#d97706" strokeDasharray="4 3"/>
    <text x="181" y="69" fontSize="10" fill="#d97706">RPC / IPC</text>
    <rect x="24" y="83" width="292" height="45" rx="6" fill="#d97706" fillOpacity=".08" stroke="#d97706"/>
    <text x="170" y="102" fontSize="12" fontWeight="600" fill="currentColor" textAnchor="middle">Pi Agent</text>
    <text x="170" y="116" fontSize="10" fill="currentColor" textAnchor="middle">Node.js + TypeScript</text>
    <path d="M170 128 V160" stroke="#d97706" strokeDasharray="4 3"/>
    <text x="181" y="147" fontSize="10" fill="#d97706">MCP / IPC Adapter</text>
    <rect x="24" y="160" width="292" height="31" rx="6" fill="#64748b" fillOpacity=".10" stroke="#94a3b8"/>
    <text x="170" y="179" fontSize="11" fill="currentColor" textAnchor="middle">Rust Financial Engine</text>
  </svg>
</card>

这会增加 Node.js 分发、进程生命周期管理、RPC 序列化、状态同步、错误传播和跨语言调试等工程成本。

对于一个需要大量本地金融数据计算、结构化工具调用以及原生 UI 交互的应用，这些成本没有充分的理由。

因此，**Pi 原版只适合作为架构参考，或者作为用户可选接入的外部 Agent，不应该成为你的默认运行时。**

## Pi 有没有 Rust 版本？

有，这次我找到了值得关注的项目：

**[pi_agent_rust](https://docs.rs/crate/pi_agent_rust/latest)**

它是从头实现的 Rust 版 Pi Agent，目前公开文档显示为 0.9.0，目标是提供原生 Rust Coding Agent。

不过，项目已经明确表示不再追求与 TypeScript Pi 完全兼容，而是发展自己的功能和架构，交付目标仍然主要是名为 `pi` 的终端程序。([docs.rs](https://docs.rs/crate/pi_agent_rust/latest))

它值得阅读，但不能仅因为它是 Rust 实现，就认为它是一个成熟、稳定、适合嵌入商业投研应用的 Agent SDK。

# 二、Rust Agent 内核：真正值得考虑的项目

这次我扩大了搜索范围，不再局限于知名 Coding Agent，而是重点寻找能够作为 Rust Library 嵌入桌面应用的项目。

| 项目 | 实际定位 | 原生嵌入 | 我的选型意见 |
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

这里最值得深入研究的是 Rig、genai 和 Everruns。

## 2.1 Rig —— 最均衡的 Rust Agent 框架

<row align="center">
  <title size="lg">Rig</title>
  <spacer/>
  <caption>0.47.2</caption>
</row>

[GitHub 源码](https://github.com/0xPlaygrounds/rig) · [rig-core 文档](https://docs.rs/rig-core/latest/rig_core/) · [rig-agent 文档](https://docs.rs/rig-agent/latest/rig_agent/)

Rig 目前的模块化程度比上一轮推荐时描述得更好。公开文档已经将模型协议与 Agent Runtime 分离。

| Crate | 职责 |
|---|---|
| `rig-core` | 模型、消息、工具、模型供应商抽象 |
| `rig-agent` | Agent Loop、Hooks、状态机、工具执行 |
| `rig-rmcp` | MCP 集成 |
| `rig-cassette` | 记录与回放适配 |

尤其是 `rig-agent`，已经提供了几个非常适合原生桌面应用的能力：

- `AgentRun`：可序列化的运行状态。
- `AgentRunner`：控制 Agent 执行。
- `AgentHook`：在执行过程中插入自定义逻辑。
- `stream()`：流式文本及工具事件。
- `run_channel()`：将运行过程与事件流分离。
- `resume()`：继续已经持久化的 Agent Run。

其状态机模块还采用了 sans-I/O 设计，将状态转换与实际 I/O 执行分离。([docs.rs](https://docs.rs/rig/latest/rig/struct.Agent.html), [docs.rs](https://docs.rs/rig-agent/latest/rig_agent/), [docs.rs](https://docs.rs/rig-core/latest/rig_core/))

这些能力对于 GPUI 非常有价值。GUI 可以订阅 Agent 事件，而不必将模型网络请求、工具执行和界面状态绑定在一起。

**优点：** 原生 Rust、模块化、多模型、已有 Agent 执行能力、较好的公开 API。

**缺点：** 尚未达到 1.0，版本迭代可能造成 API 变化；你仍然需要实现投研证据、任务持久化策略、业务权限和 Artifact 管理。

**我的结论：** 如果你希望快速开发 MVP，Rig 是最值得优先验证的方案。不要重新实现它已经具备的整个 Agent Loop。

---

## 2.2 genai —— 如果希望真正掌控 Agent 内核

<row align="center">
  <title size="lg">rust-genai</title>
  <spacer/>
  <caption>0.7.7</caption>
</row>

[GitHub 源码](https://github.com/jeremychone/rust-genai) · [Crate 文档](https://docs.rs/genai/latest/genai/)

这是我此次调研后新增的重点推荐。

genai 不试图成为完整 Agent，而是专注于统一不同模型供应商的接口。

它支持 OpenAI、Anthropic、Gemini、Ollama、DeepSeek、Kimi、GLM、通义千问、OpenRouter 等模型及服务，并提供流式响应、工具调用、推理内容保留、自定义 Endpoint、模型路由和 TLS 后端选择。([github.com](https://github.com/jeremychone/rust-genai), [docs.rs](https://docs.rs/crate/genai/latest))

它与 Rig 的区别非常重要：

| 能力 | genai | Rig |
|---|---|---|
| 模型适配 | 有 | 有 |
| 流式响应 | 有 | 有 |
| Tool Calling 协议 | 有 | 有 |
| 自动工具执行循环 | 自行实现 | 有 |
| Agent 状态机 | 自行实现 | 有 |
| Agent Hooks | 自行实现 | 有 |
| 自定义投研架构 | 自由度高 | 需要适配 |
| MVP 开发速度 | 较慢 | 较快 |

如果你选择 genai，你就可以在 Rust 中自行实现类似 Pi 的 Agent Harness，而不需要引入 Pi。

<box border radius="lg" padding={3} gap={1}>
  <box background="surface-secondary" radius="md" padding={3}>
    <title textAlign="center" size="sm">GPUI Desktop</title>
    <caption textAlign="center">Workspace · Research Panel · Artifacts</caption>
  </box>
  <row justify="center"><icon name="arrow-down" color="secondary"/></row>
  <box border={{size:1,color:"#0d9488"}} radius="md" padding={3} gap={2}>
    <title textAlign="center" size="sm">Custom Rust Agent Harness</title>
    <grid columns={2} gap={1}>
      {#each ["Agent Loop","Session State","Tool Registry","Context Management","Permission Policy","Research Evidence"] as t}
        <grid-item>
          <box background="surface" radius="sm" padding={2}><text textAlign="center" size="sm">{t}</text></box>
        </grid-item>
      {/each}
    </grid>
  </box>
  <row justify="center"><icon name="arrow-down" color="secondary"/></row>
  <box background="surface-secondary" radius="md" padding={2}>
    <title textAlign="center" size="sm">genai</title>
    <caption textAlign="center">Unified Provider SDK</caption>
  </box>
  <row justify="center"><icon name="arrow-down" color="secondary"/></row>
  <grid columns={4} gap={1}>
    {#each ["OpenAI","Claude","Gemini","DeepSeek"] as t}
      <grid-item><box border radius="sm" padding={2}><text textAlign="center" size="xs">{t}</text></box></grid-item>
    {/each}
  </grid>
</box>

**如果你希望 Agent Harness 本身成为产品最核心的技术资产，我会倾向于 genai + 自研 Rust Harness。**

但如果只是为了追求纯 Rust 而重新编写所有 Agent 基础设施，并不划算。Rig 本身也已经是 Rust。

---

## 2.3 Everruns —— 非常值得关注的新候选

[GitHub 源码](https://github.com/everruns/everruns) · [官方文档](https://docs.everruns.com/docs/)

Everruns 的定位与这个项目非常接近：一个 Rust 编写的可嵌入、可持久化 Agent Harness。

它提供两种主要运行方式：直接通过 `everruns` crate 嵌入应用，或者部署完整的 Agent 服务平台。嵌入式模式不要求部署独立服务器或 PostgreSQL。

它具有：

- 类型安全的 Rust Tool 定义。
- Agent、Session、Turn、Event 抽象。
- 任务取消和生命周期 Hooks。
- 可选的本地持久化执行状态。
- MCP、工作区、文件系统等能力扩展。
- MIT 许可证。

这些都是适合桌面 Agent 产品的特性。([github.com](https://github.com/everruns/everruns), [github.com](https://github.com/everruns/everruns/blob/main/crates/everruns/README.md), [docs.everruns.com](https://docs.everruns.com/getting-started/introduction/))

最大的风险是项目仍处于 pre-1.0 阶段，维护规模和长期 API 稳定性需要进一步验证，官方也明确提醒存在快速变化和实验性功能。

我会把它加入技术验证名单，但暂时不会直接将整个产品绑定到它上面。

---

## 2.4 Goose —— Rust 并不意味着适合直接嵌入

[GitHub 源码](https://github.com/aaif-goose/goose) · [核心 Cargo.toml](https://github.com/aaif-goose/goose/blob/main/crates/goose/Cargo.toml)

这次我检查了 Goose 的 Cargo Manifest。它采用 Apache-2.0 许可证，并且已经拆出了多个内部模块，例如：

```text
goose
goose-agent
goose-providers
goose-context-management
goose-sdk-types
goose-mcp
```

但是，完整 Goose 仍涉及大量应用层基础设施，包括 HTTP 服务、OAuth、SQLx、MCP、ACP、文件系统、进程管理、系统配置，以及可选的本地推理和语音能力。([github.com](https://github.com/aaif-goose/goose/blob/main/Cargo.toml), [github.com](https://github.com/aaif-goose/goose/blob/main/crates/goose/Cargo.toml))

对你的投研软件来说，这会带来一些问题：你可能需要同时处理 Goose 的会话系统和自己的会话系统、Goose 的工具系统和金融工具系统，以及两套权限模型。

因此我建议研究它拆分后的 `goose-agent` 和 `goose-providers`，但不默认假设这些内部 crate 已经是具有稳定公共 API 的独立 SDK。

## 2.5 Codex —— 更适合作为外部 Agent

[GitHub 源码](https://github.com/openai/codex) · [App Server 协议](https://github.com/openai/codex/blob/main/codex-rs/app-server/README.md)

Codex 是很有价值的 Agent 工程参考，尤其是权限审批、上下文管理、任务中断、会话恢复和沙箱。

不过其完整内核存在大量面向代码编辑、文件系统、Shell 和开发环境的业务设计。如果直接复用，容易使金融投研 Agent 变成一个经过大量改造的 Coding Agent。

如果未来你的用户需要运行 Codex 来编写量化策略，可以将它作为外部 Agent，通过 App Server 协议或者兼容的适配器接入，而非成为整个软件的默认内核。([github.com](https://github.com/openai/codex/blob/main/codex-rs%2Fapp-server%2FREADME.md))

# 三、Agent 内核最终如何选择？

<box border radius="lg" padding={3} gap={3}>
  <title size="md">按开发目标选择</title>
  <row align="start">
    <box background="surface-secondary" radius="md" size="44px" align="center" justify="center"><icon name="rocket" size="xl"/></box>
    <box flex={1} gap={1}>
      **尽快实现高质量 MVP**

      Rig Core + Rig Agent

      <caption>复用现有 Agent Runtime，自研金融业务层。</caption>
    </box>
  </row>
  <divider/>
  <row align="start">
    <box background="surface-secondary" radius="md" size="44px" align="center" justify="center"><icon name="cpu" size="xl"/></box>
    <box flex={1} gap={1}>
      **打造完全自主的 Rust Agent 内核**

      genai + Custom Harness

      <caption>自己控制 Agent 状态、工具、上下文及执行策略。</caption>
    </box>
  </row>
  <divider/>
  <row align="start">
    <box background="surface-secondary" radius="md" size="44px" align="center" justify="center"><icon name="workflow" size="xl"/></box>
    <box flex={1} gap={1}>
      **希望具备可恢复的长任务执行**

      Everruns

      <caption>值得验证其本地持久化和执行引擎，评估依赖体积及稳定性。</caption>
    </box>
  </row>
</box>

我的建议是先对 **Rig 与 genai** 做同一套投研任务的 PoC，Everruns 作为第三个候选。不要同时引入三个框架。

# 四、GPUI 技术栈也需要重新审视

这里有几个容易踩坑的地方，尤其是 GPUI 的版本管理及开源许可证。

## 4.1 GPUI、GPUI Kit、GPUI Fast 的关系

<box border radius="lg" padding={3} gap={2}>
  <box background="surface-secondary" radius="md" padding={2}>
    <title textAlign="center" size="md">Your Finance Application</title>
  </box>
  <row justify="center"><icon name="arrow-down" color="secondary"/></row>
  <box border radius="md" padding={3} gap={2}>
    <title textAlign="center" size="sm">GPUI Kit</title>
    <grid columns={3} gap={1}>
      {#each ["gpui-base","gpui-component","gpui-shell"] as t}
        <grid-item><box background="surface-secondary" radius="sm" padding={2}><text size="xs" textAlign="center">{t}</text></box></grid-item>
      {/each}
    </grid>
  </box>
  <row justify="center"><icon name="arrow-down" color="secondary"/></row>
  <grid columns={2} gap={2}>
    <grid-item>
      <box border={{size:1,color:"#0d9488"}} radius="md" padding={2}>
        **gpui-pre**
        <caption>Zed 原版 GPUI 快照，默认后端</caption>
      </box>
    </grid-item>
    <grid-item>
      <box border radius="md" padding={2}>
        **GPUI Fast**
        <caption>Longbridge 性能优化分支，可选后端</caption>
      </box>
    </grid-item>
  </grid>
</box>

[GPUI Kit](https://github.com/longbridge/gpui-kit) 当前已经发展成一套较完整的桌面应用基础设施，而不仅仅是组件库。

官方 README 给出的依赖版本为 `0.12`，默认使用固定的上游 GPUI 快照，也可以切换到 GPUI Fast 后端。([github.com](https://github.com/longbridge/gpui-kit/blob/main/README.md?plain=1))

| 项目 | 是否引入 | 原因 |
|---|---|---|
| GPUI | 是 | 原生渲染基础 |
| gpui-kit | 是 | 应用基础设施及组件 |
| gpui-base | 间接引入 | 窗口、Root 等基础能力 |
| gpui-component | 是 | 表格、Dock、菜单、输入框 |
| gpui-shell | 否 | 第一版没有 JS 应用运行时需求 |
| gpui-fast | 暂缓 | 根据真实性能测试决定 |

推荐从官方示例的最简单配置开始：

```toml
[dependencies]
gpui-kit = "0.12"
```

**不要随意同时引入 Zed Git main 上的 GPUI 和 gpui-kit。**

因为不同版本的 GPUI 即使具有相同的 Rust 类型名称，也可能属于不同的 crate 实例，导致 Entity、Context、Window 等类型无法互用。

## 4.2 Zed 的许可证问题

这一点如果你计划做商业软件，尤其值得关注。

- Zed 应用主体：主要采用 GPL-3.0-or-later。
- GPUI 框架：Apache-2.0。
- GPUI Kit 软件源码：Apache-2.0。

这意味着你可以基于 GPUI 和 GPUI Kit 开发商业软件，但不能默认将 Zed 的 Workspace、Editor、Agent Panel 等所有源码直接复制进闭源项目。需要逐个检查 crate 的许可证。([github.com](https://github.com/zed-industries/zed), [github.com](https://github.com/zed-industries/zed/blob/main/crates/gpui/Cargo.toml), [github.com](https://github.com/longbridge/gpui-kit))

## 4.3 Longbridge Lite 也不是纯 Rust 投研终端

[Longbridge Lite](https://github.com/longbridge/longbridge-lite) 实际上是通过 GPUI Shell 将 JavaScript 应用运行在原生 GPUI 桌面环境中的架构示例。

它的 Cargo Manifest 引入了 `gpui-shell`，并涉及 QuickJS 相关依赖。([github.com](https://github.com/longbridge/longbridge-lite), [github.com](https://github.com/longbridge/longbridge-lite/blob/main/Cargo.toml))

所以我也会调整上一轮对它的定位：

- 参考股票终端的 UI、行情数据展示和交互逻辑。
- 不直接采用其 JavaScript Shell 架构。
- 用 Rust 实现自己的金融 Workspace。

除非你明确需要让 Agent 动态生成可执行 UI 插件，否则第一版没有必要引入 JavaScript Runtime。

# 五、金融数据依赖逐项审查

## 5.1 SQLite：SQLx 还是 rusqlite？

| | SQLx | rusqlite |
|---|---|---|
| API | 异步 | 同步 |
| 连接池 | 内置 | 可额外引入 |
| Migration | 内置支持 | 自行管理或使用扩展库 |
| PostgreSQL 扩展 | 支持 | 不支持 |
| 桌面应用适用性 | 高 | 高 |
| 我的选择 | 首选 | 轻量备选 |

[SQLx](https://github.com/launchbadge/sqlx) 支持 Tokio、SQLite、连接池和异步数据访问。不过其 SQLite 驱动底层依然使用 SQLite C 库，并非完全纯 Rust 实现。([docs.rs](https://docs.rs/crate/sqlx/latest))

如果你要实现多 Agent 并发任务、会话恢复、异步数据写入，我建议使用 SQLx。

注意开启 SQLite WAL 模式、设置合理的 busy timeout，并控制事务持续时间。SQLite 不会因为采用异步 API 就自动变成多写入者数据库。

## 5.2 DuckDB、Polars、Arrow：不应该全部引入

上一轮推荐这三个组件同时使用，我认为对于 MVP 而言有些过度设计。

| 项目 | 功能 | 第一版 |
|---|---|---|
| [DuckDB](https://github.com/duckdb/duckdb-rs) | 本地分析型 SQL 引擎 | 引入 |
| [Polars](https://github.com/pola-rs/polars) | DataFrame 及表达式计算 | 暂缓 |
| [Arrow Rust](https://github.com/apache/arrow-rs) | 列式内存数据格式 | 按需 |
| Parquet | 列式持久化文件格式 | 按需 |

DuckDB 本身已经提供 SQL、聚合、窗口函数、Parquet 读写和 Arrow 数据交换等能力。其 Rust SDK 是底层 DuckDB C API 的封装，使用 `bundled` feature 可以在构建时编译 DuckDB。([duckdb.org](https://duckdb.org/docs/current/clients/rust))

而 Polars 自身也是一个功能丰富的计算引擎，当前公开版本包含大量可选 feature，第一版全量引入没有必要。([docs.rs](https://docs.rs/polars/latest/polars/index.html), [docs.rs](https://docs.rs/crate/polars/latest/features))

### 为什么我更倾向于 DuckDB？

因为你的用户实际上是 Agent。

LLM 已经非常擅长生成 SQL，可以直接通过 SQL 表达很多投研需求。例如筛选最近一个报告期营收同比增长超过 20%、毛利率超过 50% 的公司：

```sql
SELECT
    symbol,
    revenue_yoy,
    gross_margin,
    pe_ttm
FROM latest_fundamentals
WHERE revenue_yoy > 0.20
  AND gross_margin > 0.50
ORDER BY pe_ttm ASC;
```

比起让 Agent 学习特定 DataFrame API，SQL 是更通用的数据操作接口。

但不能直接将无限制的 DuckDB Connection 暴露给 Agent。需要禁用或限制外部文件访问、网络访问、扩展加载及写入操作，并设置内存、执行时间和结果行数限制。

## 5.3 Tantivy：适合金融文档搜索，但不是必须

[Tantivy](https://github.com/quickwit-oss/tantivy) 是 Rust 原生全文搜索库，支持 BM25、增量索引、字段检索和自定义分词器，不需要部署 Elasticsearch。

中文金融文档可以搭配 jieba 或其他中文分词器。([github.com](https://github.com/quickwit-oss/tantivy))

我建议：

- MVP：SQLite FTS5。
- 需要海量研报、公告、复杂字段检索时：Tantivy。
- 需要语义召回时：再增加 Embedding 和向量检索。

不要为了实现 RAG 而一开始部署完整的向量数据库。

## 5.4 LanceDB：暂时不引入

[LanceDB](https://github.com/lancedb/lancedb) 确实有原生 Rust SDK，并且支持进程内运行、持久化向量搜索、全文检索和 Arrow 数据。([docs.rs](https://docs.rs/lancedb/latest/lancedb/))

但它本身已经是一套相当完整的数据基础设施。

如果同时引入 DuckDB、Polars、Arrow、LanceDB 和 Tantivy，需要面对依赖版本协调、索引维护、数据同步、编译体积等问题。

建议等到你确实需要跨大量研报做语义检索后，再评估 LanceDB。

## 5.5 rust_decimal：明确保留

[rust_decimal](https://github.com/paupino/rust-decimal) 非常适合金融金额、价格和固定精度计算。

不过当前主分支正在开发不稳定的 2.0 Alpha，建议先使用稳定的 1.x。([github.com](https://github.com/paupino/rust-decimal))

```toml
rust_decimal = { version = "1", features = ["serde", "macros"] }
```

不需要所有数据都使用 Decimal：

| 数据 | 推荐类型 |
|---|---|
| 股票价格 | Decimal |
| 持仓成本 | Decimal |
| 交易金额 | Decimal |
| 股数、成交量 | i64 / u64 或适合碎股的 Decimal |
| 收益率 | f64 |
| 回归分析 | f64 |
| 技术指标 | f64 |
| 图表坐标 | f32 |

财务计算还需要明确货币、精度和舍入规则，不能仅仅依赖 Decimal 类型保证正确性。

## 5.6 PyO3：不适合作为 Agent 默认执行环境

[PyO3](https://github.com/PyO3/pyo3) 可以把 Python 解释器嵌入 Rust 程序，但是会增加 Python 动态库、解释器版本和应用打包的复杂性。([docs.rs](https://docs.rs/crate/pyo3/latest), [docs.rs](https://docs.rs/crate/pyo3/latest/source/guide/src/building-and-distribution.md))

我建议纯 Rust 主程序不要默认依赖 PyO3。

如果未来需要 Pandas、NumPy、SciPy、AKShare 或 Qlib，可以通过独立的 Python Worker 进程调用。它必须具备独立的资源限制和文件、网络访问控制；仅仅使用子进程并不能构成安全沙箱。

# 六、行情与金融数据源

对于 Rust 金融桌面软件，[Longbridge OpenAPI](https://github.com/longbridge/openapi) 是非常值得优先验证的数据 SDK。

它并不仅仅提供实时行情。当前 Rust SDK 文档已经包含：

| Context | 功能 |
|---|---|
| QuoteContext | 行情、K 线、期权、自选股 |
| FundamentalContext | 财报、估值、股息、公司信息 |
| ContentContext | 新闻、社区内容 |
| MarketContext | 市场状态、指数成分等 |
| CalendarContext | 财报、分红、IPO、宏观日历 |
| PortfolioContext | 汇率、组合盈亏分析 |
| TradeContext | 订单、资产、持仓 |

这意味着它可能覆盖你 MVP 所需要的大量数据能力，减少自行开发 Provider 的成本。具体市场和数据权限仍需要按照账号及 API 授权验证。([github.com](https://github.com/longbridge/openapi), [github.com](https://github.com/longbridge/openapi/blob/main/rust/README.md))

第一版只引入行情和研究能力，不需要向 Agent 注册下单工具。

建议数据源的扩展顺序：

| 数据源 | 使用场景 |
|---|---|
| Longbridge | 原生 Rust 行情、财务及市场数据 |
| SEC EDGAR | 美股原始财报 |
| FRED | 宏观经济数据 |
| Tushare | A 股结构化数据 |
| AKShare | 可选 Python Worker 数据源 |
| 商业数据 API | 专业用户及授权数据 |

# 七、MCP 和 ACP 是否真的有必要？

这两个协议需要区分优先级。

## MCP：值得第一阶段就支持

[rmcp](https://github.com/modelcontextprotocol/rust-sdk) 是官方 Rust MCP SDK，使用 Tokio 运行时，提供 MCP Client 和 Server，以及 stdio、Streamable HTTP 等传输方式。([github.com](https://github.com/modelcontextprotocol/rust-sdk))

它适合做你的外部工具协议。

但在软件内部，没有必要为了追求 MCP 化而让每个 Rust 模块都通过 MCP 相互通信。

```mermaid
flowchart TD
    A[GPUI] --> C[Finance Services]
    B[Built-in Agent] --> T[Tool Registry]
    E[External Agent] --> M[MCP Server]
    M --> T
    T --> C
    C --> D[Data Engine]
```

内置 Agent 可以直接调用 Rust Tool Registry，外部 Agent 则通过 MCP 使用相同的工具。

## ACP：可选集成层，而不是核心架构

[ACP Rust SDK](https://github.com/agentclientprotocol/rust-sdk) 提供原生 Rust Client、Agent 和 Proxy 实现，能够支持流式输出、权限请求及会话等交互。

但 ACP 的原始设计领域仍然是 Coding Agent 与编辑器之间的通信。([github.com](https://github.com/agentclientprotocol/rust-sdk/blob/main/README.md), [github.com](https://github.com/agentclientprotocol/rust-sdk/blob/main/src/agent-client-protocol/README.md))

金融研究特有的对象，比如估值模型、数据表格、K 线配置、财报引用、研究证据和任务产物，并不会自动因为采用 ACP 而获得支持。

因此：

**内部设计自己的 Agent Event 和 Artifact 协议，外部再通过 ACP Adapter 兼容其他 Agent。**

# 八、修订后的完整依赖清单

按照本地优先、原生桌面、最小必要依赖的原则，我会这样选择。

| 模块 | 推荐依赖 | 优先级 |
|---|---|---|
| GUI | `gpui-kit` | 核心 |
| 异步运行时 | `tokio` | 核心 |
| Agent SDK | `rig-core` + `rig-agent` | 核心候选 |
| 替代模型 SDK | `genai` | 二选一 |
| MCP | `rmcp` | 核心 |
| HTTP | `reqwest` | 核心 |
| 序列化 | `serde`、`serde_json` | 核心 |
| 工具 Schema | `schemars` | 核心 |
| 错误处理 | `thiserror`、`anyhow` | 核心 |
| 应用数据库 | `sqlx` + SQLite | 核心 |
| 分析数据库 | `duckdb` | 核心 |
| 金融数值 | `rust_decimal` | 核心 |
| 时间 | `chrono`、`chrono-tz` | 核心 |
| 唯一标识 | `uuid` | 核心 |
| 日志 | `tracing`、`tracing-subscriber` | 核心 |
| 取消任务 | `tokio-util` | 核心 |
| 流式操作 | `futures` | 核心 |
| 行情数据 | `longbridge` | 核心候选 |
| 密钥存储 | `keyring` | 正式发布前 |
| Markdown 解析 | `pulldown-cmark` | 按需 |
| 缓存 | `moka` | 按需 |
| 数值矩阵计算 | `nalgebra` / `ndarray` | 按需 |
| 全文搜索 | `tantivy` | 第二阶段 |
| 数据计算 | `polars` | 第二阶段 |
| 向量检索 | `lancedb` | 第二阶段 |
| 外部 Agent | `agent-client-protocol` | 第二阶段 |
| Python 集成 | 独立 Worker | 第二阶段 |
| 分布式追踪 | `opentelemetry` | 第二阶段 |
| JS Runtime | 不引入 | 排除 |
| Pi Runtime | 不引入 | 排除 |
| 完整 Goose | 不引入 | 排除 |

这里基础工具库的推荐属于常规 Rust 工程选型；我没有逐个编译测试其最新版本的组合兼容性，因此没有为所有 crate 强行指定具体版本号。

# 九、我更推荐的 Agent 内核架构

真正值得你设计的不是一个通用聊天机器人，而是一个独立于 GPUI、具有金融领域能力的 Agent Runtime。

<box border radius="lg" padding={3} gap={2}>
  <grid columns={3} gap={1}>
    {#each ["GPUI Desktop","Headless CLI","MCP Server"] as t}
      <grid-item><box background="surface-secondary" radius="md" padding={3}><text textAlign="center" weight="medium" size="sm">{t}</text></box></grid-item>
    {/each}
  </grid>
  <row justify="center"><icon name="arrow-down" color="secondary"/></row>
  <box border radius="md" padding={2}>
    <title textAlign="center" size="sm">Application Services</title>
    <caption textAlign="center">Commands · Queries · Domain Events</caption>
  </box>
  <row justify="center"><icon name="arrow-down" color="secondary"/></row>
  <box border={{size:1,color:"#0d9488"}} radius="md" padding={3} gap={2}>
    <title textAlign="center" size="md">Research Runtime</title>
    <grid columns={2} gap={1}>
      {#each ["Agent Sessions","Context Builder","Tool Execution","Skills Loader","Permission Policy","Task Checkpoints","Evidence Store","Artifact Manager"] as t}
        <grid-item><box background="surface-secondary" padding={2} radius="sm"><text textAlign="center" size="sm">{t}</text></box></grid-item>
      {/each}
    </grid>
  </box>
  <row justify="center"><icon name="arrow-down" color="secondary"/></row>
  <grid columns={2} gap={2}>
    <grid-item>
      <box border radius="md" padding={3}>
        **LLM Backend**
        <caption>Rig / genai</caption>
      </box>
    </grid-item>
    <grid-item>
      <box border radius="md" padding={3}>
        **Finance Engine**
        <caption>Data · SQL · Valuation</caption>
      </box>
    </grid-item>
  </grid>
  <row justify="center"><icon name="arrow-down" color="secondary"/></row>
  <grid columns={3} gap={1}>
    {#each ["SQLite","DuckDB","Market APIs"] as t}
      <grid-item><box background="surface-secondary" padding={2} radius="md"><text textAlign="center" size="sm">{t}</text></box></grid-item>
    {/each}
  </grid>
</box>

## 9.1 Agent Runtime 不应依赖 GPUI

你的 `agent-core` 不应当出现以下类型：

```rust
gpui::Context
gpui::Window
gpui::Entity
```

Agent Core 应该是能够独立进行测试、在 CLI 中运行，并且可以部署到服务器的普通 Rust Library。

GPUI 通过异步事件订阅来展示状态。

## 9.2 对 Agent 内核做抽象

这是我建议设计的应用侧接口示意，并不是 Rig 或 genai 的现成 API。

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

然后可以有多个实现：

```text
AgentBackend
├── RigBackend
├── NativeBackend
├── EverrunsBackend
└── ExternalAgentBackend
```

不过第一版只实现 `RigBackend`，其余保留设计上的扩展可能性即可。

这样未来你发现 Rig 不合适，可以切换到 genai + 自研 Harness，而不需要重写 GPUI、金融工具、研究报告和用户会话系统。

## 9.3 Agent Tool 不应该只返回字符串

金融投研工具需要提供结构化结果及证据。

例如：

```rust
pub struct ToolOutput {
    pub summary: String,
    pub artifact_ids: Vec<ArtifactId>,
    pub evidence: Vec<EvidenceRef>,
    pub structured_data: serde_json::Value,
}
```

对于获取十万条 K 线这样的任务，不应该将十万条记录全部传入模型上下文。

工具应该将数据存入本地数据引擎，并返回：

```json
{
  "dataset_id": "market_data_001",
  "row_count": 100000,
  "columns": ["date", "open", "high", "low", "close"],
  "summary": "Historical daily OHLC data",
  "source": "market_data_provider"
}
```

Agent 可以再通过 `query_dataset`、`calculate_indicator`、`create_chart` 等工具继续操作数据。

**让 Agent 持有数据引用，而不是持有全部数据。**

这是股票投研软件和普通 Coding Agent 非常不同的地方。

# 十、推荐重点阅读的源码项目

这次我重新按照你的 Rust 应用目标排列优先级。

| 优先级 | 项目 | 重点研究内容 |
|---|---|---|
| 01 | [GPUI Kit](https://github.com/longbridge/gpui-kit) | 原生组件、表格、Dock |
| 02 | [Rig](https://github.com/0xPlaygrounds/rig) | Agent Runtime、状态机、Hooks |
| 03 | [rust-genai](https://github.com/jeremychone/rust-genai) | 多模型协议抽象 |
| 04 | [Everruns](https://github.com/everruns/everruns) | 可持久化 Agent Harness |
| 05 | [Zed](https://github.com/zed-industries/zed) | Workspace、Agent UI |
| 06 | [Longbridge OpenAPI](https://github.com/longbridge/openapi) | 金融数据领域模型 |
| 07 | [Goose](https://github.com/aaif-goose/goose) | 权限、工具扩展、上下文管理 |
| 08 | [Codex](https://github.com/openai/codex) | 任务生命周期、安全、恢复 |
| 09 | [Dexter](https://github.com/virattt/dexter) | 金融研究 Agent 工作流 |
| 10 | [NautilusTrader](https://github.com/nautechsystems/nautilus_trader) | Rust 金融领域模型、事件驱动 |
| 11 | [OpenBB](https://github.com/OpenBB-finance/OpenBB) | 数据 Provider 及金融工具 |
| 12 | [Pi](https://github.com/earendil-works/pi) | Agent Loop 和扩展机制的设计思想 |

Pi 的阅读优先级下降了，因为你并不是在开发一个 Coding Agent 的衍生产品。

# 十一、正式决定 Agent 内核前的验证清单

我建议用 Rig、genai 和 Everruns 实现完全相同的一个小型股票投研任务，测试它们是否满足以下要求。

{@body const groups=[["基础执行",["支持 OpenAI、Claude、DeepSeek 等目标模型","支持流式文本及 Tool Calling","支持并行或受控串行的工具调用","支持任务取消和超时"]],["金融业务适配",["能直接注册 Rust 强类型工具","能够返回 Artifact 和数据集引用","支持工具执行前权限检查","支持 Token、费用和工具次数限制"]],["桌面集成",["可独立于 GPUI 运行","事件流能够驱动 GPUI 界面","支持会话及任务持久化","异常退出后能够恢复或安全终止"]],["工程质量",["macOS、Windows、Linux 构建验证","编译时间及二进制体积测试","依赖许可证及安全审计","模型协议兼容和错误恢复测试"]]]}
{@body const [ticks,setTicks]=DIL.useState({})}
<card gap={3}>
  <row align="center">
    <title size="md">Agent Kernel PoC</title>
    <spacer/>
    <caption>{Object.values(ticks).filter(Boolean).length}/16</caption>
  </row>
  <box height={5} background="surface-tertiary" radius="full" clip>
    <box height={5} background="#0d9488" width={`${Object.values(ticks).filter(Boolean).length/16*100}%`} radius="full"/>
  </box>
  {#each groups as g,i}
    **{g[0]}**
    {#each g[1] as t,j}
      <checkbox checked={!!ticks[`${i}-${j}`]} onChange={v=>setTicks(old=>({...old,[`${i}-${j}`]:v}))} lineThrough={!!ticks[`${i}-${j}`]}>{t}</checkbox>
    {/each}
    {#if i<3}<divider/>{/if}
  {/each}
</card>

尤其要验证工具执行到一半时取消任务、网络中断、模型返回非法 JSON、行情 API 限流、上下文超限等异常情况。

很多 Agent Framework 的 Hello World 看上去都很好，但真正的差异是在异常场景下体现的。

---

# 十二、最终推荐

如果现在就由我来创建这个 Rust 项目，我会采用下面这套更克制的方案：

```yaml
Language: Rust 2024
UI: GPUI Kit

Agent:
  Runtime: Rig Agent
  Model SDK: Rig Core
  Domain Harness: Custom Rust
  Protocol: rmcp
  Skills: SKILL.md

Database:
  Application: SQLite + SQLx
  Analytics: DuckDB
  Search: SQLite FTS5

Finance:
  Market Data: Longbridge
  Decimal: rust_decimal
  Calculation: Native Rust

Infrastructure:
  Runtime: Tokio
  HTTP: reqwest
  Serialization: Serde
  Schema: Schemars
  Logging: tracing

Deferred:
  - Polars
  - LanceDB
  - Tantivy
  - ACP
  - Python Worker
  - Multi-Agent
```

初始项目也不需要拆成几十个 crate：

```text
research-terminal/
├── crates/
│   ├── desktop/
│   ├── workspace/
│   ├── agent/
│   ├── finance/
│   ├── storage/
│   └── protocol/
├── skills/
├── assets/
├── migrations/
├── Cargo.toml
└── Cargo.lock
```

**这次调研后的最终判断：Rig 是目前我更推荐的内置 Agent Runtime 候选，genai 是自主研发 Agent Harness 的首选底层 SDK，Everruns 则是值得重点验证的新方案。Pi 不适合作为默认依赖。**

本次结论依据公开源码、Cargo Manifest、官方文档及 docs.rs 的 API 信息，并非实际构建和 Benchmark 的结果。尤其是 GPUI 版本兼容性、Rig 的持续执行能力、Everruns 的依赖体积以及各平台打包问题，还需要通过 PoC 验证。

另外，我认为你的软件最值得投入研发的地方，其实不是重新实现一遍 Pi，而是构建一个 **Finance Harness**：

让 Agent 拥有金融数据查询、确定性计算、研究工作区、可编辑产物以及可追溯证据的能力。通用 Agent Loop 可以复用现有 Rust 库，而这套金融领域运行环境才是你的核心技术壁垒。

-----

> 用户可以BYOK。fmp 网站我有api key可以用，要不先只支持这一个数据源吧，之后看情况加。用户可以输入这个api key然后使用来自fmp的数据源来获取数据。所有的依赖你都检查一遍，确保没问题。

我会以「纯 Rust 桌面端、用户自带模型 API Key、FMP 唯一金融数据源」为基线，重新审核依赖，重点检查版本冲突、跨平台打包、密钥安全和 FMP 的实际接口权限，并把不必要的依赖从 MVP 中移除。

这次我建议把产品方案进一步收敛为：

**Rust + GPUI + BYOK Agent + FMP 数据源 + 本地研究工作区。**

你的软件不需要承担模型推理费用，也不需要购买行情数据后再统一分发给用户。用户分别配置自己的 LLM API Key 和 FMP API Key，桌面客户端直接访问相应的服务。

这样的产品尤其适合个人开发者启动，服务器成本和基础设施复杂度都比较低。

不过，这次核查发现了一个比 Rust 依赖选型更重要的问题：**FMP 的最新 AI 使用条款。** 需要在正式发布前确认。

# 一、最终确定的产品原则

| 项目 | 设计决策 |
|---|---|
| 应用形式 | 原生桌面应用 |
| 开发语言 | Rust |
| UI | GPUI Kit |
| 大模型 | 用户自带 API Key（BYOK） |
| 金融数据 | FMP，第一版唯一数据源 |
| 云端服务器 | MVP 不需要 |
| 用户数据 | 默认本地存储 |
| Agent | Rust 原生内置运行时 |
| 外部运行时 | 不依赖 Node.js、Python |
| 研究方式 | Agent 调用结构化金融工具 |
| 自动交易 | 不支持 |
| 数据源扩展 | 预留接口，不提前实现 |

我会按这个范围审核依赖。当前执行环境没有可用的 Rust 工具链，且无法连接 crates.io 下载依赖，所以这次能够完成的是公开文档、版本、依赖声明、许可证和架构层面的审核，**不能把它描述为已经通过 Cargo 编译及跨平台测试。**

# 二、FMP 作为唯一数据源

## 2.1 BYOK 架构

<card gap={2}>
  <svg viewBox="0 0 340 282" width="100%">
    <rect x="9" y="8" width="322" height="175" rx="9" fill="#64748b" fillOpacity=".05" stroke="#94a3b8" strokeDasharray="5 3"/>
    <text x="170" y="26" fontSize="10" textAnchor="middle" fill="currentColor">Local Desktop Application</text>
    <rect x="24" y="37" width="292" height="36" rx="6" fill="#64748b" fillOpacity=".13"/>
    <text x="170" y="59" fontSize="12" fontWeight="600" textAnchor="middle" fill="currentColor">GPUI Research Workspace</text>
    <path d="M170 73 V84 H95 V96 M170 84 H245 V96" stroke="currentColor" opacity=".5" fill="none"/>
    <rect x="24" y="96" width="142" height="42" rx="5" fill="#6366f1" fillOpacity=".12" stroke="#818cf8"/>
    <text x="95" y="114" fontSize="11" fontWeight="600" textAnchor="middle" fill="currentColor">Agent Runtime</text>
    <text x="95" y="128" fontSize="9" textAnchor="middle" fill="currentColor">Model API Key</text>
    <rect x="174" y="96" width="142" height="42" rx="5" fill="#0d9488" fillOpacity=".1" stroke="#0d9488"/>
    <text x="245" y="114" fontSize="11" fontWeight="600" textAnchor="middle" fill="currentColor">FMP Client</text>
    <text x="245" y="128" fontSize="9" textAnchor="middle" fill="currentColor">FMP API Key</text>
    <path d="M166 117 H174" stroke="currentColor" opacity=".5"/>
    <rect x="92" y="148" width="156" height="24" rx="4" fill="#64748b" fillOpacity=".12"/>
    <text x="170" y="163" fontSize="10" textAnchor="middle" fill="currentColor">OS Credential Store</text>
    <path d="M95 138 V148 M245 138 V148 M95 183 V218 M245 183 V218" stroke="currentColor" opacity=".5" strokeDasharray="3 3"/>
    <rect x="24" y="218" width="142" height="48" rx="6" fill="#6366f1" fillOpacity=".12" stroke="#818cf8"/>
    <text x="95" y="238" fontSize="11" fontWeight="600" textAnchor="middle" fill="currentColor">LLM Providers</text>
    <text x="95" y="252" fontSize="9" textAnchor="middle" fill="currentColor">OpenAI / Claude / Others</text>
    <rect x="174" y="218" width="142" height="48" rx="6" fill="#0d9488" fillOpacity=".1" stroke="#0d9488"/>
    <text x="245" y="238" fontSize="12" fontWeight="600" textAnchor="middle" fill="currentColor">FMP Stable API</text>
    <text x="245" y="252" fontSize="9" textAnchor="middle" fill="currentColor">Financial Data</text>
    <text x="170" y="203" fontSize="9" textAnchor="middle" fill="currentColor">Direct HTTPS</text>
  </svg>
  <caption>客户端直连服务，不经过你自己的 API 中转服务器。两类密钥独立存储和使用。</caption>
</card>

## 2.2 FMP 最新条款需要重视

我检查了 FMP 在 **2026 年 11 月 17 日** 生效的[服务条款](https://site.financialmodelingprep.com/terms-of-service)，其中已经包含专门的 AI Use Policy。

需要注意：

- 个人订阅只允许规定范围内的个人用途。
- 不允许未经许可重新分发金融数据。
- 不允许通过缓存积累数据来规避订阅限制。
- 向 AI 模型传输 FMP 数据存在专门的使用条件。
- 不允许使用 FMP 数据进行模型训练或模型开发。
- 官方明确允许符合条件的个人用户使用自己的 API Key 接入官方 FMP MCP 等获授权集成。

([site.financialmodelingprep.com](https://site.financialmodelingprep.com/terms-of-service))

这不代表你的 BYOK 软件一定不能开发，但也**不能认为用户自带 FMP Key 就自动解决了数据授权问题**。

如果是你自己开发、自用的工具，可以按个人计划允许的范围进行验证。如果未来准备公开发布或商业化，我建议直接向 FMP 确认以下三个场景是否得到许可：第三方 BYOK 桌面客户端展示数据、Agent 将数据发送给模型进行推理、以及本地缓存和导出研究报告。

[FMP 商业授权咨询](https://site.financialmodelingprep.com/enterprise-contact)

## 2.3 FMP 不需要额外引入第三方 SDK

我建议直接使用 `reqwest + serde` 编写自己的 FMP Client。

FMP 本身是标准 REST API，使用第三方金融 SDK 反而会增加接口更新滞后、数据类型不准确及维护中断的风险。

统一使用官方 Stable API：

```text
https://financialmodelingprep.com/stable/
```

不要使用旧版 `/api/v3/` 和 `/api/v4/` 接口。FMP 已经停止向新订阅用户提供 Legacy API。([site.financialmodelingprep.com](https://site.financialmodelingprep.com/faqs))

另外，FMP 官方支持通过 HTTP Header 传递 API Key，而不必放在 URL 中。这样更容易避免密钥出现在访问日志里。([site.financialmodelingprep.com](https://site.financialmodelingprep.com/developer/docs))

```http
GET /stable/profile?symbol=AAPL
Host: financialmodelingprep.com
apikey: YOUR_API_KEY
```

## 2.4 第一版支持的金融接口

| 模块 | FMP Stable Endpoint | 优先级 |
|---|---|---|
| 股票搜索 | `/search-symbol` | P0 |
| 公司搜索 | `/search-name` | P0 |
| 公司详情 | `/profile` | P0 |
| 股票报价 | `/quote` | P0 |
| 历史 K 线 | `/historical-price-eod/full` | P0 |
| 利润表 | `/income-statement` | P0 |
| 资产负债表 | `/balance-sheet-statement` | P0 |
| 现金流量表 | `/cash-flow-statement` | P0 |
| 关键财务指标 | `/key-metrics` | P0 |
| 财务比率 | `/ratios` | P0 |
| 股票筛选 | `/company-screener` | P1 |
| 分析师预期 | `/analyst-estimates` | P1 |
| 股票新闻 | `/news/stock` | P1 |
| 财报电话会议 | `/earning-call-transcript` | P2 |
| 收入构成 | `/revenue-product-segmentation` | P2 |
| 分时行情 | `/historical-chart/5min` | P2 |

官方文档已经覆盖了行情、历史价格、三大财务报表及财务指标等主要研究需求。([site.financialmodelingprep.com](https://site.financialmodelingprep.com/developer/docs/quickstart), [site.financialmodelingprep.com](https://site.financialmodelingprep.com/developer/docs/stable/income-statement), [site.financialmodelingprep.com](https://site.financialmodelingprep.com/developer/docs/stable/key-metrics), [site.financialmodelingprep.com](https://site.financialmodelingprep.com/developer/docs/stable/historical-price-eod-full))

第一版完全可以只依赖 FMP，无须再增加 Longbridge、Tushare 或 AKShare。

不过，具体 Endpoint 是否可用，必须根据用户订阅的权限进行测试。

## 2.5 不同 FMP 订阅的兼容性

<grid columns={2} gap={2}>
  <grid-item>
    <box border radius="lg" padding={3} gap={1}>
      **Basic**
      <title size="2xl">$0<text color="secondary" size="xs"> / 月</text></title>
      <caption>250 次请求 / 天</caption>
      基础行情及公司资料
    </box>
  </grid-item>
  <grid-item>
    <box border radius="lg" padding={3} gap={1}>
      **Starter**
      <title size="2xl">$19<text color="secondary" size="xs"> / 月</text></title>
      <caption>300 次请求 / 分钟</caption>
      美股、历史数据及基础财务
    </box>
  </grid-item>
  <grid-item>
    <box border radius="lg" padding={3} gap={1}>
      **Premium**
      <title size="2xl">$49<text color="secondary" size="xs"> / 月</text></title>
      <caption>750 次请求 / 分钟</caption>
      更完整的基本面及分时行情
    </box>
  </grid-item>
  <grid-item>
    <box border radius="lg" padding={3} gap={1}>
      **Ultimate**
      <title size="2xl">$99<text color="secondary" size="xs"> / 月</text></title>
      <caption>3,000 次请求 / 分钟</caption>
      全球市场及财报电话会议等
    </box>
  </grid-item>
</grid>

<caption>美元价格，付费套餐为官网当前年付折算价格。各套餐还存在滚动 30 天流量限制及具体数据权限限制。([site.financialmodelingprep.com](https://site.financialmodelingprep.com/pricing-plans))</caption>

软件不应该假定所有用户都有 Ultimate 订阅。

建议设置一个 `ProviderCapabilities` 机制，根据实际接口调用结果识别功能权限。当用户没有对应权限时，Agent 应该明确说明数据不可用，而不是编造数据或者无限重试。

---

# 三、Agent 内核：最终选择 Rig

这次明确了 BYOK 模式后，我认为可以先确定使用 **Rig 0.47.2**，没有必要同时引入 genai 和 Everruns。

## 3.1 一个非常重要的版本变化

我检查了 Rig 0.47 的迁移文档，发现它新增了一个默认启用的 `cli` feature。

如果直接写：

```toml
rig = "0.47"
```

会额外编译面向 Coding Agent 的 CLI 模块。

这不是我们需要的。

Rig 官方针对 Library 使用场景给出了关闭默认 feature 的方式：([docs.rs](https://docs.rs/crate/rig/latest/source/MIGRATING.md))

```toml
rig = {
    version = "=0.47.2",
    default-features = false,
    features = ["reqwest", "agent", "derive", "rustls"]
}
```

实际 Cargo.toml 中可以写成单行。

这比引入完整 Goose、Codex 或 Pi 更符合你的需求。

## 3.2 Rig 能否满足 BYOK？

可以作为首选候选。

Rig 提供模型供应商抽象、API Key 配置、自定义服务地址、工具调用、流式响应及 Agent 状态管理。例如 Anthropic 的配置类型就明确包含 `api_key`、`base_url` 和 API 协议版本。([docs.rs](https://docs.rs/crate/rig-core/latest), [docs.rs](https://docs.rs/rig/latest/rig/providers/anthropic/struct.AnthropicConfig.html))

建议第一版只支持以下模型协议：

| 模型供应商 | 接入方式 | 优先级 |
|---|---|---|
| OpenAI | 原生 API | P0 |
| Anthropic | 原生 Messages API | P0 |
| Google Gemini | 原生 API | P1 |
| DeepSeek | 对应 Provider | P1 |
| OpenRouter | 对应 Provider | P1 |
| 自定义模型 | OpenAI Compatible | P1 |
| Ollama | 本地模型接口 | P2 |

支持用户配置 Base URL 和 Model ID，但不能简单认为所有 OpenAI Compatible API 都支持相同的工具调用行为。

每个模型配置都应有一个测试连接功能，分别验证文本生成、流式输出和 Tool Calling。

## 3.3 Agent 内核只保留一个

| 项目 | 最终决定 |
|---|---|
| Rig | 引入 |
| genai | 不引入，保留替代可能 |
| Everruns | 暂不引入 |
| Pi | 不引入 |
| Pi Rust | 不引入 |
| Goose | 仅参考 |
| Codex | 仅参考 |
| LangGraph | 不引入 |

Rig 当前的 `AgentRunner` 支持流式执行、Hooks、事件通道和从持久化状态恢复运行。([docs.rs](https://docs.rs/rig/latest/rig/struct.AgentRunner.html))

这使你不需要从零开发整个 Agent Loop。

但我们仍然需要在 Rig 上构建金融领域的运行环境，包括 API 用量控制、金融工具注册、证据追踪和可编辑产物。

---

# 四、全部 MVP 依赖审核

以下版本是截至 2026 年 12 月 6 日公开资料中的版本或建议采用的版本系列。版本存在不代表整个依赖组合已经通过编译。

## 4.1 GUI 及 Agent 核心依赖

| 依赖 | 建议版本 | 审核结论 |
|---|---|---|
| [gpui-kit](https://docs.rs/crate/gpui-kit/latest) | 0.12.0 | <text color="warning">重点验证</text> |
| [rig](https://docs.rs/crate/rig/latest) | 0.47.2 | <text color="warning">重点验证</text> |
| [tokio](https://docs.rs/tokio/latest) | 1.54.1 | 保留 |
| [tokio-util](https://docs.rs/tokio-util/latest) | 0.7.20 | 保留 |
| [futures-util](https://docs.rs/futures-util/latest) | 0.3.34 | 保留 |
| [reqwest](https://docs.rs/reqwest/latest) | 0.13.5 | 保留，检查 Rig 间接依赖版本 |

### GPUI Kit

`gpui-kit 0.12.0` 已经包含匹配的 GPUI、gpui-base 和 gpui-component 依赖。默认 GPUI 后端固定在 `gpui-pre 0.3.15`。([docs.rs](https://docs.rs/crate/gpui-kit/latest))

因此我们只需要：

```toml
gpui-kit = "=0.12.0"
```

不另外直接引入：

- gpui
- gpui-pre
- gpui-component
- gpui-base
- gpui-fast
- gpui-shell

这些要么是间接依赖，要么是目前不需要的额外后端。

GPUI Kit 本身仍然处于快速迭代阶段，必须锁定版本。

### 跨平台要求

| 平台 | 官方构建环境 |
|---|---|
| macOS | macOS 15+、Xcode Command Line Tools |
| Windows | Windows 10+、VS 2022 C++ Build Tools、MSVC、CMake |
| Linux | Clang、GCC、Wayland/X11、字体及系统库 |

这是 GPUI Kit 当前官方安装文档中的要求。([gpui-kit.com](https://gpui-kit.com/docs/installation/))

需要注意，Rust 原生桌面应用并不意味着没有任何 C/C++ 或系统库依赖。

### Tokio 与 GPUI 的配合

建议让 GPUI 管理 UI 线程，让一个独立的 Tokio Runtime 管理网络请求、Agent 执行及数据库操作。

<box border radius="lg" padding={3} gap={2}>
  <grid columns={2} gap={2}>
    <grid-item>
      <box background="surface-secondary" radius="md" padding={3}>
        **GPUI Runtime**
        <caption>Window · Render · Entity · Input</caption>
      </box>
    </grid-item>
    <grid-item>
      <box background="surface-secondary" radius="md" padding={3}>
        **Tokio Runtime**
        <caption>LLM · FMP · Database · Tasks</caption>
      </box>
    </grid-item>
  </grid>
  <row justify="center"><icon name="arrow-up-down" color="secondary"/></row>
  <box border radius="md" padding={2}>
    <title size="sm" textAlign="center">Typed Commands & Events</title>
    <caption textAlign="center">mpsc · oneshot · CancellationToken</caption>
  </box>
</box>

不建议在每个 GPUI 窗口或每次 Agent 请求中创建新的 Tokio Runtime，也不应该在 UI 主线程执行 `block_on()`。

## 4.2 数据序列化依赖

| 依赖 | 建议版本 | 用途 |
|---|---|---|
| [serde](https://docs.rs/serde/latest) | 1.0 | FMP API DTO |
| [serde_json](https://docs.rs/serde_json/latest) | 1.0 | JSON、Tool 调用 |
| [schemars](https://docs.rs/schemars/latest) | 1.2 | JSON Schema |
| [rust_decimal](https://docs.rs/rust_decimal/latest) | 1.43 | 金融精确计算 |
| [chrono](https://docs.rs/chrono/latest) | 0.4 | 财报日期、时间 |
| [uuid](https://docs.rs/uuid/latest) | 1.x | Agent、会话、Artifact ID |

### 一个容易被忽略的金融精度问题

FMP 返回的财务数据可能包含大整数、浮点数及 null。

因此不能简单地将所有 JSON 数字先解析成 `f64`，再转换为 Decimal。

建议：

```toml
serde_json = { version = "1", features = ["arbitrary_precision"] }

rust_decimal = {
    version = "1.43",
    features = ["serde", "serde-with-arbitrary-precision"]
}
```

在 API DTO 层明确使用适合 JSON 的反序列化方式，在应用数据库中使用定点整数或者十进制字符串保存需要精确计算的数值。

`rust_decimal` 的官方文档也说明了浮点转换可能带来的精度损失。([docs.rs](https://docs.rs/crate/rust_decimal/latest))

`schemars` 采用 1.x 版本，但要注意生成的 JSON Schema 并不一定完全符合各个模型供应商支持的 Schema 子集，需要在模型适配层进行处理。([docs.rs](https://docs.rs/crate/schemars/latest))

## 4.3 本地数据库

这一次我建议进一步缩减依赖。

**第一版只使用 SQLite，不使用 DuckDB。**

| 依赖 | 决定 |
|---|---|
| [sqlx](https://docs.rs/crate/sqlx/latest) | 引入 |
| rusqlite | 不引入 |
| DuckDB | 暂缓 |
| Polars | 暂缓 |
| Arrow | 暂缓 |
| Parquet | 暂缓 |
| Tantivy | 暂缓 |
| LanceDB | 暂缓 |

原因是我们第一版使用 FMP 按需获取数据，FMP 已经提供大量筛选、财务指标及分析接口。没有必要先在本地复制一个庞大的金融数据库。

SQLx 当前版本是 0.9.1。我建议先对该版本进行兼容性验证：

```toml
sqlx = {
    version = "=0.9.1",
    default-features = false,
    features = ["sqlite", "runtime-tokio", "migrate", "macros"]
}
```

SQLx 的 SQLite 驱动使用 `libsqlite3-sys`，而 Cargo 的依赖图中只能存在一个可链接的 SQLite sys crate 版本。SQLx 0.9 放宽了这部分依赖的版本范围，但如果其他依赖又引入不兼容的 SQLite 版本，仍然可能导致 Cargo 解析失败。([docs.rs](https://docs.rs/crate/sqlx/latest), [docs.rs](https://docs.rs/sqlx/latest/sqlx/sqlite/))

因此不要同时引入 `rusqlite`，也不要过早引入具有独立存储引擎的 Agent 框架。

## 4.4 BYOK 密钥安全

这是本次新增的核心依赖。

| 依赖 | 建议版本 | 职责 |
|---|---|---|
| [keyring](https://docs.rs/keyring/latest) | 4.2.0 | 密钥持久化 |
| [secrecy](https://docs.rs/secrecy/latest) | 0.10.3 | 内存中的敏感数据保护 |

`keyring 4.2.0` 默认支持相应操作系统的凭据存储后端。([docs.rs](https://docs.rs/crate/keyring/latest/features))

<grid columns={3} gap={2}>
  <grid-item>
    <box border radius="md" padding={2} align="center">
      <icon name="apple" size="2xl"/>
      **macOS**
      <caption>Keychain</caption>
    </box>
  </grid-item>
  <grid-item>
    <box border radius="md" padding={2} align="center">
      <icon name="monitor" size="2xl"/>
      **Windows**
      <caption>Credential Manager</caption>
    </box>
  </grid-item>
  <grid-item>
    <box border radius="md" padding={2} align="center">
      <icon name="terminal" size="2xl"/>
      **Linux**
      <caption>Secret Service</caption>
    </box>
  </grid-item>
</grid>

而 `secrecy` 可以减少密钥意外被 Debug 输出、复制以及残留在内存中的风险，但不能保证密钥永远不会泄露。([docs.rs](https://docs.rs/crate/secrecy/latest))

严禁将密钥明文保存到：

```text
settings.json
config.toml
SQLite
Agent Session
Tool Logs
Research Reports
Git Repository
```

SQLite 只保存密钥引用，例如：

```json
{
  "provider": "fmp",
  "credential_ref": "finance-terminal/fmp/default"
}
```

Linux 如果没有可用的凭据存储服务，则允许用户选择仅在本次运行期间使用密钥，而不是静默退回到明文保存。

## 4.5 日志及错误处理

| 依赖 | 建议版本 | 用途 |
|---|---|---|
| [tracing](https://docs.rs/tracing/latest) | 0.1.44 | 结构化日志 |
| [tracing-subscriber](https://docs.rs/tracing-subscriber/latest) | 0.3.23 | 日志过滤与输出 |
| [thiserror](https://docs.rs/thiserror/latest) | 2.0 | Library 类型化错误 |
| [anyhow](https://docs.rs/anyhow/latest) | 1.0 | 应用层错误处理 |

这些都是常规 Rust 基础设施，暂时没有引入分布式日志系统的必要。

特别是 `tracing`，需要禁止默认记录完整的 HTTP 请求 Header、模型请求体和 FMP 原始返回内容。

## 4.6 MCP 依赖

[rmcp](https://github.com/modelcontextprotocol/rust-sdk) 当前版本为 3.12.1，支持 Tokio 和新的 MCP 协议规范。([github.com](https://github.com/modelcontextprotocol/rust-sdk))

它本身是适合 Rust 应用的依赖。

但是根据你这次明确的产品范围，我建议把它放到第二阶段，作为可选的 Cargo Feature。

原因是内置 Agent 可以直接调用 Rust 工具，不需要先经过 MCP Server。

等未来需要支持外部 Agent、官方 FMP MCP 集成或第三方 MCP 工具时，再正式引入并进行协议安全、版本兼容及数据授权检查。

---

# 五、推荐的 Cargo.toml

这是一份经过文档审核的初始依赖配置，适合用于建立第一个 Cargo Workspace 和进行编译验证。

不是已经成功编译的锁定文件。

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

这里有几个有意做出的决策：

**不使用 `features = ["full"]` 作为所有依赖的默认设置，不使用 Git main 作为依赖，不引入 nightly-only 业务代码，不同时使用多个 Agent Framework。**

GPUI Kit 和 Rig 的版本精确锁定，是因为它们的 API 还在快速变化。其他基础库则通过 `Cargo.lock` 锁定实际解析版本。

Rig 0.47 的迁移文档显示其 Workspace 使用 Rust 1.95.0 构建，但这不代表整个应用的最低支持版本就是 1.95.0。最终 Rust Toolchain 需要根据所有依赖的 MSRV 和 GPUI 的构建要求共同确定。

---

# 六、整个项目的依赖架构

<card gap={2}>
  <svg viewBox="0 0 350 390" width="100%">
    <rect x="20" y="8" width="310" height="43" rx="6" fill="#64748b" fillOpacity=".13" stroke="#94a3b8"/>
    <text x="175" y="25" textAnchor="middle" fontSize="12" fontWeight="600" fill="currentColor">Desktop</text>
    <text x="175" y="40" textAnchor="middle" fontSize="10" fill="currentColor">GPUI Kit</text>
    <path d="M175 51 V65" stroke="currentColor" opacity=".45"/>
    <rect x="20" y="65" width="310" height="36" rx="6" fill="#64748b" fillOpacity=".08" stroke="#94a3b8"/>
    <text x="175" y="87" textAnchor="middle" fontSize="12" fontWeight="600" fill="currentColor">Application Services</text>
    <path d="M175 101 V114 H92 V125 M175 114 H258 V125" stroke="currentColor" opacity=".45" fill="none"/>
    <rect x="12" y="125" width="160" height="88" rx="6" fill="#6366f1" fillOpacity=".09" stroke="#818cf8"/>
    <text x="92" y="145" fontSize="12" fontWeight="600" textAnchor="middle" fill="currentColor">Agent</text>
    {#each ["Rig Runtime","Model Configuration","Skills / Tools","Research Sessions"] as t,i}
      <text x="92" y={161+i*13} fontSize="10" textAnchor="middle" fill="currentColor">{t}</text>
    {/each}
    <rect x="178" y="125" width="160" height="88" rx="6" fill="#0d9488" fillOpacity=".09" stroke="#0d9488"/>
    <text x="258" y="145" fontSize="12" fontWeight="600" textAnchor="middle" fill="currentColor">Finance</text>
    {#each ["FMP Client","Financial Models","Valuation / Indicators","Evidence / Artifacts"] as t,i}
      <text x="258" y={161+i*13} fontSize="10" textAnchor="middle" fill="currentColor">{t}</text>
    {/each}
    <path d="M172 175 H178 M92 213 V226 H258 V213 M175 226 V239" stroke="currentColor" opacity=".45" fill="none"/>
    <rect x="12" y="239" width="326" height="46" rx="6" fill="#64748b" fillOpacity=".08" stroke="#94a3b8"/>
    <text x="175" y="257" textAnchor="middle" fontSize="12" fontWeight="600" fill="currentColor">Infrastructure</text>
    <text x="175" y="274" textAnchor="middle" fontSize="10" fill="currentColor">Tokio · Reqwest · SQLx · Keyring</text>
    <path d="M175 285 V298 H64 V309 M175 298 V309 M175 298 H286 V309" stroke="currentColor" opacity=".45" fill="none"/>
    {#each [["Model API","BYOK"],["SQLite","Local State"],["FMP API","BYOK"]] as t,i}
      <rect x={12+i*111} y="309" width="104" height="43" rx="6" fill="#64748b" fillOpacity=".12" stroke="#94a3b8"/>
      <text x={64+i*111} y="327" fontSize="11" fontWeight="600" textAnchor="middle" fill="currentColor">{t[0]}</text>
      <text x={64+i*111} y="341" fontSize="9" textAnchor="middle" fill="currentColor">{t[1]}</text>
    {/each}
    <text x="175" y="377" textAnchor="middle" fontSize="10" fill="currentColor" opacity=".65">No mandatory cloud backend or external runtime</text>
  </svg>
</card>

推荐的目录结构：

```text
finance-terminal/
├── Cargo.toml
├── Cargo.lock
├── rust-toolchain.toml
├── deny.toml
│
├── crates/
│   ├── desktop/
│   │   └── src/
│   │       ├── main.rs
│   │       ├── workspace/
│   │       ├── settings/
│   │       ├── charts/
│   │       └── agent_panel/
│   │
│   ├── agent/
│   │   └── src/
│   │       ├── runtime.rs
│   │       ├── models.rs
│   │       ├── session.rs
│   │       ├── events.rs
│   │       ├── context.rs
│   │       └── tools/
│   │
│   ├── finance/
│   │   └── src/
│   │       ├── provider.rs
│   │       ├── fmp/
│   │       │   ├── client.rs
│   │       │   ├── endpoints.rs
│   │       │   ├── dto.rs
│   │       │   └── error.rs
│   │       ├── models/
│   │       ├── valuation/
│   │       └── indicators/
│   │
│   ├── storage/
│   │   ├── migrations/
│   │   └── src/
│   │
│   └── credentials/
│       └── src/
│
├── skills/
├── assets/
├── tests/
└── .github/workflows/
```

不需要单独创建几十个 crate，先使用这五个就足够。

---

# 七、FMP Client 的实现设计

虽然第一版只支持 FMP，仍然应该预留数据源的抽象边界。

但不要提前实现复杂的插件系统。

```rust
#[allow(async_fn_in_trait)]
pub trait FinancialDataProvider {
    async fn search(
        &self,
        query: &str,
    ) -> Result<Vec<Symbol>, DataError>;

    async fn quote(
        &self,
        symbol: &Symbol,
    ) -> Result<Quote, DataError>;

    async fn company_profile(
        &self,
        symbol: &Symbol,
    ) -> Result<CompanyProfile, DataError>;

    async fn historical_prices(
        &self,
        request: HistoricalPriceRequest,
    ) -> Result<Vec<Candle>, DataError>;

    async fn financial_statements(
        &self,
        request: StatementRequest,
    ) -> Result<FinancialStatements, DataError>;
}
```

初期可以使用泛型或具体的 `FmpProvider` 实现。未来如果需要运行时切换不同 Provider，再设计对象安全的异步接口。

避免 FMP 原始 JSON 数据结构直接污染整个应用：

```mermaid
flowchart LR
    A[FMP API] --> B[FMP DTO]
    B --> C[Domain Models]
    C --> D[Finance Services]
    D --> E[GPUI]
    D --> F[Agent Tools]
```

例如公司资料、股票报价、K 线和财务报表，都转换为你的内部领域模型。

未来增加其他数据供应商时，不需要修改 GUI 和 Agent 的工具接口。

## 7.1 限流及错误处理

FMP Client 至少需要处理以下错误：

| 错误 | 行为 |
|---|---|
| Invalid API Key | 停止请求，提示更新密钥 |
| Unauthorized Endpoint | 提示订阅权限不足 |
| Rate Limited | 遵守限流，延迟或终止 |
| Network Timeout | 有限次数重试 |
| Server Error | 指数退避 |
| Empty Response | 标记数据不可用 |
| Invalid Response | 返回结构化解析错误 |
| Cancelled | 停止当前任务 |

FMP 官方明确列出了 401、429 和 500 等常见错误。([site.financialmodelingprep.com](https://site.financialmodelingprep.com/developer/docs/quickstart))

不要每个 Agent Tool 自己维护一个 API Client。整个应用应该共享同一个 FMP 请求调度器。

这样才能避免多 Agent 或多个窗口同时刷新数据时消耗过多配额。

---

# 八、设置页面应该如何设计

我建议设置页面采用类似 Zed 的简洁设计，并将 AI 模型配置和金融数据配置彻底分离。

<card gap={3}>
  <row align="center">
    <icon name="settings" size="lg"/>
    <title size="lg">Settings</title>
  </row>
  <divider/>
  <row align="start" gap={3}>
    <box width="100px" gap={3}>
      <text color="secondary" size="sm">General</text>
      <box background="surface-tertiary" padding={2} radius="sm">
        <text weight="medium" size="sm">AI Providers</text>
      </box>
      <text size="sm">Market Data</text>
      <text color="secondary" size="sm">Agent</text>
      <text color="secondary" size="sm">Privacy</text>
    </box>
    <box flex={1} gap={3}>
      <title size="md">AI Providers</title>
      <caption>Bring your own API key.</caption>
      {#each ["OpenAI","Anthropic","Google Gemini","Custom Provider"] as t,i}
        <row align="center">
          <box flex={1} gap={0}>
            **{t}**
            <caption>{i===0?"API key configured":"Not configured"}</caption>
          </box>
          <icon name={i===0?"circle-check":"chevron-right"} color={i===0?"success":"secondary"}/>
        </row>
      {/each}
      <divider/>
      <title size="md">Market Data</title>
      <row align="center">
        <box flex={1} gap={0}>
          **Financial Modeling Prep**
          <caption>Stable REST API</caption>
        </box>
        <badge color="secondary">BYOK</badge>
      </row>
      <label>API Key</label>
      <box border radius="md" padding={2}>
        <row align="center">
          <text color="secondary">••••••••••••••••••••</text>
          <spacer/>
          <icon name="eye-off" color="secondary"/>
        </row>
      </box>
      <box border radius="md" padding={2} align="center">
        <text weight="medium" size="sm">Test Connection</text>
      </box>
      <caption><icon name="lock" inline size="xs"/> Credentials are stored in your system keychain.</caption>
    </box>
  </row>
</card>
<caption>设置界面概念示意，不是已连接的真实配置页面。</caption>

用户首次打开应用时，只需要完成两个配置：

1. 配置一个支持 Tool Calling 的模型。
2. 输入 FMP API Key 并验证连接。

即使用户没有配置模型 API Key，也应该能够正常查看 FMP 行情和财务报表。

这样 Agent 和普通金融终端功能就不会相互依赖。

---

# 九、Agent 工具设计

既然只使用 FMP，第一版的工具系统可以非常干净。

| Tool | 数据来源 |
|---|---|
| `search_stock` | FMP |
| `get_company_profile` | FMP |
| `get_quote` | FMP |
| `get_historical_prices` | FMP |
| `get_income_statement` | FMP |
| `get_balance_sheet` | FMP |
| `get_cash_flow_statement` | FMP |
| `get_key_metrics` | FMP |
| `get_financial_ratios` | FMP |
| `screen_stocks` | FMP |
| `get_stock_news` | FMP |
| `compare_companies` | FMP + Rust |
| `calculate_dcf` | Rust |
| `calculate_growth_rates` | Rust |
| `calculate_technical_indicators` | Rust |
| `create_chart` | GPUI Workspace |
| `create_research_report` | 本地 Artifact |
| `update_watchlist` | SQLite |

我不建议给 Agent 提供一个类似 `call_fmp_api(url, params)` 的通用工具。

这会让模型直接控制 URL、参数和请求范围，不仅容易浪费 API 配额，也增加密钥泄露和数据访问失控的风险。

应该只暴露语义清晰、参数强类型化、带有请求限制的金融工具。

每个工具的执行结果都应包含数据来源和时间信息。

例如：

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

这样 Agent 生成的研报才能区分最新价格、历史财务数据、模型估算结果以及用户自定义假设。

---

# 十、删除或延后上一轮的依赖

这些依赖不一定有技术问题，但没有必要进入第一版。

| 依赖 | 决定 | 原因 |
|---|---|---|
| Pi | 删除 | Node.js 运行时 |
| Goose | 删除 | 完整 Agent 应用过重 |
| Everruns | 删除 | 与 Rig 功能重叠 |
| genai | 删除 | 与 Rig 模型适配重叠 |
| Longbridge SDK | 删除 | 只支持 FMP |
| AKShare | 删除 | Python 依赖 |
| Tushare SDK | 删除 | 暂无多数据源需求 |
| PyO3 | 删除 | Python 分发复杂 |
| QuickJS | 删除 | 暂无 JS 插件需求 |
| DuckDB | 延后 | 暂无大规模本地分析需求 |
| Polars | 延后 | 暂无复杂 DataFrame 需求 |
| Arrow | 延后 | 暂无跨引擎列式数据交换 |
| Parquet | 延后 | 暂无海量本地行情存储 |
| Tantivy | 延后 | SQLite 搜索暂时足够 |
| LanceDB | 延后 | 第一版不做大规模 RAG |
| MCP / rmcp | 延后 | 内置 Agent 直接调用工具 |
| ACP | 延后 | 暂不接入外部 Agent |
| OpenTelemetry | 延后 | 单机程序使用 tracing |
| Moka | 延后 | 初期缓存机制可以很简单 |
| nalgebra | 延后 | 基础金融计算暂时不需要 |
| ndarray | 延后 | 暂无矩阵计算需求 |
| chrono-tz | 按需 | 涉及市场时区及 DST 时引入 |
| pulldown-cmark | 按需 | 自研 Markdown 解析展示时引入 |

---

# 十一、如何真正确保依赖没有问题

仅查看 GitHub Star、docs.rs 和许可证是不够的。

必须设置项目的工程准入标准。

建议安装以下开发工具，它们不需要进入最终应用的运行时依赖：

| 工具 | 用途 |
|---|---|
| `cargo-audit` | RustSec 安全漏洞检查 |
| `cargo-deny` | 许可证、依赖来源及漏洞检查 |
| `cargo-nextest` | 测试执行 |
| `cargo-machete` | 未使用依赖检测 |
| `cargo-udeps` | 可选的依赖检查 |
| Clippy | Rust 静态分析 |
| rustfmt | 代码格式化 |

每次调整依赖后执行：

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

重点检查以下依赖链：

```text
gpui-kit
    └── gpui-pre

rig
    └── rig-core
    └── rig-agent
    └── rig-reqwest

reqwest
    └── rustls
    └── crypto provider

sqlx
    └── libsqlite3-sys

keyring
    └── OS-specific credential store
```

尤其是 TLS 加密后端、SQLite 原生链接库、GPUI 版本和 JSON Schema 版本。

## 依赖验收清单

{@body const auditGroups=[{name:"依赖构建",items:["Cargo Workspace 依赖解析成功","GPUI 仅使用一个匹配版本","Rig 不引入不必要的 CLI","TLS 后端及 SQLite sys crate 无冲突","Cargo.lock 提交并锁定"]},{name:"跨平台验证",items:["macOS 原生构建及启动","Windows MSVC 构建及启动","Linux Wayland / X11 构建及启动","系统凭据存储读写测试"]},{name:"BYOK 与金融 API",items:["OpenAI / Anthropic 流式工具调用","FMP API Key 验证","FMP 订阅权限识别","FMP 限流与任务取消","财务数值及 null 字段正确解析","日志和崩溃报告无密钥泄露"]},{name:"发布安全",items:["cargo audit 无未处置漏洞","cargo deny 许可证审核","FMP 数据展示及 AI 使用授权确认","使用模拟金融数据完成 Agent 回归测试"]}]}
{@body const [checked,setChecked]=DIL.useState({})}
<card gap={3}>
  <row align="center">
    <title size="md">Dependency Acceptance Checklist</title>
    <spacer/>
    <caption>{Object.values(checked).filter(Boolean).length}/19</caption>
  </row>
  <box background="surface-tertiary" height={6} radius="full" clip>
    <box background="#0d9488" height={6} width={`${Object.values(checked).filter(Boolean).length/19*100}%`} radius="full"/>
  </box>
  {#each auditGroups as group,i}
    **{group.name}**
    {#each group.items as item,j}
      <checkbox checked={!!checked[`${i}-${j}`]} onChange={v=>setChecked(old=>({...old,[`${i}-${j}`]:v}))} lineThrough={!!checked[`${i}-${j}`]}>{item}</checkbox>
    {/each}
    {#if i<3}<divider/>{/if}
  {/each}
</card>

这里特意要求使用模拟金融数据做 Agent 回归测试，是因为 FMP 最新 AI Policy 还对 AI 系统评估和开发用途设置了限制。正式使用真实 FMP 数据做评估前，需要确认授权。

---

# 十二、最终确定的技术栈

<box border radius="lg" padding={3} gap={3}>
  <row align="center">
    <icon name="monitor" size="xl"/>
    <box flex={1} gap={0}>
      **Desktop**
      <caption>Rust 2024 + GPUI Kit</caption>
    </box>
  </row>
  <divider/>
  <row align="center">
    <icon name="brain-circuit" size="xl"/>
    <box flex={1} gap={0}>
      **Agent**
      <caption>Rig + 自研金融领域 Harness + BYOK</caption>
    </box>
  </row>
  <divider/>
  <row align="center">
    <icon name="chart-candlestick" size="xl"/>
    <box flex={1} gap={0}>
      **Financial Data**
      <caption>FMP Stable API + 自研 Rust Client</caption>
    </box>
  </row>
  <divider/>
  <row align="center">
    <icon name="database" size="xl"/>
    <box flex={1} gap={0}>
      **Storage**
      <caption>SQLite + SQLx</caption>
    </box>
  </row>
  <divider/>
  <row align="center">
    <icon name="shield-check" size="xl"/>
    <box flex={1} gap={0}>
      **Security**
      <caption>Keyring + Secrecy + Rustls</caption>
    </box>
  </row>
  <divider/>
  <row align="center">
    <icon name="cpu" size="xl"/>
    <box flex={1} gap={0}>
      **Infrastructure**
      <caption>Tokio + Reqwest + Serde + Tracing</caption>
    </box>
  </row>
</box>

与最初的架构相比，现在的方案已经精简很多。

没有 Node.js，没有 Python，没有云端服务器，没有向量数据库，没有多个 Agent 框架，没有多个金融数据供应商。

**目前我认为最应该优先验证的是 GPUI Kit + Rig + Tokio + FMP Client + SQLx + Keyring 这六个部分的集成。** 其余基础库的选择相对常规。

本次已经完成核心直接依赖的公开资料审核及原有依赖的取舍，但尚未实际生成 Cargo.lock、编译完整依赖树、运行安全审计或使用你的 FMP Key 测试接口。因此不能保证零冲突或零漏洞。FMP 的正式使用授权也是目前尚未解决的发布前置条件。

产品定位上，我更倾向于将它定义成一个 **Local-first、BYOK 的金融投研 IDE**，而不是金融数据平台。你的核心资产应该是原生研究工作区、Agent Harness、金融工具和分析体验，而不是数据本身。