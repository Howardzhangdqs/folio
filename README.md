# Folio

> 一个面向金融投研的 **Local-first、BYOK、Agent-Native 桌面投研 IDE**（智能体原生投研工作站）。

## 项目定位与技术基线

本项目打造了一个类似 Zed / Cursor 之于软件开发的金融投资研究工作站——Agent 与人类共享底层业务服务与工作区，通过强类型金融工具调用数据、执行纯 Rust 确定性计算、绘制原生 GPUI K 线图，并生成可点击溯源的研究产物（Artifact 与 EvidenceRef）。

- **语言与界面**：Rust (`2024` Edition，工具链锁定 [`rust-toolchain.toml`](./rust-toolchain.toml) `1.100.1`) + GPUI Kit (`=0.12.0`)
- **Agent 内核**：Rig (`=0.47.2`，禁用默认 `cli` feature) + 自研 Finance Harness + BYOK
- **金融数据源（MVP）**：Financial Modeling Prep (FMP) Stable REST API + 自研 Rust Client（BYOK，支持离线 `MockFinancialProvider` 零配置演示）
- **本地存储与安全**：SQLite WAL + SQLx (`=0.9.1`)、Keyring (`=4.2.0`) + Secrecy (`0.10`) + Rustls
- **异步与基础设施**：单全局 Tokio Runtime + Reqwest (`0.13`) + Serde (`arbitrary_precision`) + `rust_decimal` (`1.43`) + Tracing

## 仓库结构

```text
folio/
├── Cargo.toml                   # Workspace 依赖锁定（gpui-kit=0.12.0, rig=0.47.2, sqlx=0.9.1, keyring=4.2.0）
├── Cargo.lock                   # 锁定传递依赖图
├── rust-toolchain.toml          # Rust 1.100.1 + rustfmt + clippy
├── deny.toml                    # cargo-deny 许可证与禁止依赖策略
├── crates/
│   ├── credentials/             # OS Keyring / 显式内存会话模式 / Secrecy 密钥保护与掩码预览
│   ├── storage/                 # SQLx SQLite WAL 连接池、0001_initial 迁移与全量 DAO
│   ├── finance/                 # FMP Stable API 16 端点、共享限流调度器、DCF/成长率/指标引擎与 Mock 数据集
│   ├── agent/                   # 零 GPUI 耦合的 AgentBackend(Rig/Mock)、18 强类型工具、Schema 裁剪与 Skills 加载
│   └── desktop/                 # GPUI Kit 多栏工作区、原生 Canvas K 线图、财报/DCF/Artifact 视图与 BYOK 设置页
├── skills/                      # 7 套内置投研方法论 SKILL.md 模板
└── docs/                        # 研发计划与技术选型归档
```

## 快速构建、测试与运行

```bash
# 1. 代码格式检查与静态审计
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings

# 2. 运行全部单元测试与无头 Agent 集成测试（离线使用 Mock 数据集，无需真实 API Key）
cargo test --workspace --locked

# 3. 启动桌面应用
cargo run -p folio-desktop --locked
```

> 首次启动即可在内置 **Mock Demo** 模式下体验 `NVDA` / `AAPL` / `MSFT` / `AMD` / `TSM` 的原生 K 线图、三大财报、DCF 估值建模与离线研究闭环；如需接入实时数据与真实大模型，可在软件内 **Settings (BYOK)** 分别配置 FMP API Key（通过 HTTP Header `apikey` 认证）与 OpenAI / Anthropic / Gemini / DeepSeek / OpenRouter / Custom OpenAI / Ollama 密钥（密钥仅保存于系统凭据库）。

## 文档导航

| 文档 | 说明 |
|---|---|
| [`docs/software-plan.md`](./docs/software-plan.md) | **软件研发计划**：产品范围、分层架构、依赖治理、接口契约、Phase 0–4 路线图与风险登记册。 |
| [`docs/conversation-archive.md`](./docs/conversation-archive.md) | **完整对话归档**：3 轮技术调研与收敛全记录。 |
| [`docs/raw-conversation.md`](./docs/raw-conversation.md) | **原始对话导出**：未经加工的原始对话记录。 |
