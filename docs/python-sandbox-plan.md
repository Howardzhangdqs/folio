# Folio 跨平台隔离 Python 科学计算沙箱与工作区感知扩展方案

> 本文档整理自架构设计与安全选型讨论，作为 Folio 下一阶段新增「隔离 Python 科学计算沙箱」及「工作区上下文感知能力」的正式技术规格与实施依据。

---

## 一、背景与核心设计原则

当前 `folio-agent` 仅内置 18 个固定强类型工具（如两阶段 DCF、SMA/RSI/MACD 计算等），面对灵活的量化分析场景（如蒙特卡洛估值模拟、多资产收益率相关性矩阵、因子回归、自定义回测等）能力受限；同时，Agent 尚无法主动读取用户的自选股与历史研究产物。

本次扩展的核心定位为：**在 Folio 内部构建一个纯计算导向的「无头科学计算引擎（Headless Compute Engine）」**。Python 沙箱仅负责读取受控金融数据并执行科学计算、产出结构化结果；所有视觉图表、表格渲染交由桌面端原生 GPUI 组件完成，最终投研解读由 Agent 汇总反馈给用户。

必须严格遵守以下 **5 条不可妥协的设计红线**：

1. **完全独立的运行时**：不扫描、不探测、不调用宿主机系统内的任何 Python（禁止 `which python3` 或读取宿主机环境变量/`site-packages`），100% 自包含。
2. **文件系统物理隔离**：沙箱代码严禁读取、列举或写入宿主机任意文件（包括用户主目录、`folio.db`、配置文件及临时目录）。
3. **包管理硬锁定**：运行期禁止安装任何第三方包；仅提供预装且只读的科学计算与数学标准库白名单，剔除 `pip`/`venv`/`setuptools` 及展示/网络/系统执行库。
4. **网络完全隔离 + 受控内置取数接口**：沙箱内物理断网，禁止访问任何外部 URL 或本地回环端口；所有股票行情、财报、自选股与产物数据一律通过内置 `folio` SDK 经受控内存通道向 Rust 宿主申请。
5. **Windows / macOS / Linux 三端一致**：不依赖平台专有容器/内核提权差异，一套核心代码保证三端桌面端行为、隔离强度与接口完全一致。

---

## 二、技术选型与总体架构

### 2.1 核心选型：`Rust Wasmtime` + 静态链接 `wasi-python`

| 架构层 | 选型方案 | 核心依据 |
| :--- | :--- | :--- |
| **宿主沙箱引擎** | 新增 workspace crate `crates/sandbox`（`folio-sandbox`），内嵌 `wasmtime`（关闭不必要特性，启用 `runtime` + `cranelift` / `.cwasm` AOT 加载） | 纯 Rust 嵌入、内存安全、三端零差异、支持指令燃料/Epoch 精准熔断与线性内存上限控制 |
| **Python 运行时** | 静态编译的 `wasm32-wasip1` CPython 发行版（如 `ClayGendron/wasi-python`，Apache-2.0 协议） | 官方 Tier-2 WASI 支持；将 `numpy / pandas / scipy / statsmodels / scikit-learn` 等 C/Fortran 扩展静态链接入单个 `.wasm`，无需动态加载 `.so/.pyd` |
| **通信机制** | 同进程内存双工流（`WasiCtx` 内存 `stdin/stdout` 管道 + 二进制帧 RPC） | 零端口占用、零 Windows 防火墙弹窗、内存级吞吐（延迟 < 1ms）、三端逻辑完全统一 |

### 2.2 总体数据流

```text
用户指令 / Skill
      │
      ▼
folio-agent (run_python_analysis)
      │ 传入分析代码 + 预算策略 + 只读上下文授权
      ▼
folio-sandbox (Wasmtime Engine)
  ├─ 内存限制 (StoreLimits: 512MB) + 超时中断 (Epoch / 30s)
  ├─ 零宿主机目录挂载 + 零网络 Socket + 内存只读 stdlib & /folio.py
  └─ WASI 内存双工管道 (stdin/stdout 二进制帧 RPC)
          ▲                        │
          │ 返回脱敏列式数据         │ folio.get_watchlist / get_candles / emit_*
          │                        ▼
  Rust Host Bridge (严格校验标的、预算限流、自动记录 EvidenceRef 与审计日志)
      │
      ├─► folio-finance (FinancialDataProvider + FMP Keyring 密钥 + 缓存)
      └─► folio-storage (WatchlistDao / ArtifactDao / ToolAuditLog)
```

### 2.3 运行时分发与冷启动加速

- **运行时存放位置**：统一放在应用私有数据目录（Linux `~/.local/share/folio/runtime/`、macOS `~/Library/Application Support/folio/runtime/`、Windows `%LOCALAPPDATA%\folio\runtime\`），发布安装包可选择随包内置，也可支持「首次启用科学计算引擎时自动下载离线包并执行 SHA-256 强校验」。
- **`.cwasm` 预编译缓存**：首次加载 `python.wasm` 时，调用 `wasmtime::Module::serialize()` 生成当前 CPU 架构的 `.cwasm` 机器码缓存文件并校验版本指纹；后续每次分析直接 `Module::deserialize_file()`，将引擎初始化降至数十毫秒级别。

---

## 三、多层安全隔离与资源护栏

采用**「WASI 字节码能力隔离 + Python 引导器纵深拦截 + Rust 资源配额熔断」**三重防线，并严格执行 **Fail-Closed（默认拒绝）** 原则：

### 3.1 WASI 能力模型硬隔离（第一道防线）
- **零文件系统访问**：构建 `WasiCtxBuilder` 时**不调用** `preopened_dir` 挂载任何宿主机路径；仅提供纯内存只读虚拟文件/zipimport，挂载精简版 Python 标准库与只读 `/folio.py`（未来如升级 WASI-VFS，所有宿主机真实路径均物理不可见）。
- **零网络能力**：不启用 `inherit_network()`，不提供任何 TCP/UDP/DNS Socket 能力；即使恶意代码尝试底层 syscall 建连也会直接报错拒绝。
- **零环境变量泄露**：不调用 `inherit_env()`，严禁把 `FMP_API_KEY`、LLM API Key、用户路径等任何宿主机环境变量注入沙箱。

### 3.2 Python 引导层包白名单（第二道防线）
- **预装库范围锁定**：构建期仅保留科学计算所需库，裁剪 `pip`、`ensurepip`、`setuptools`、`wheel`、`venv`、`tkinter`、`idlelib`、`test`、`http`、`urllib`、`socket`、`subprocess`、`multiprocessing` 等模块。
- **允许导入的白名单包**：
  - **科学计算核心**：`numpy`、`pandas`、`scipy`、`statsmodels`、`scikit-learn`
  - **数学与基础库**：`math`、`cmath`、`statistics`、`decimal`、`fractions`、`random`、`datetime`、`time`、`json`、`csv`、`collections`、`itertools`、`functools`、`operator`、`re`、`io`、`typing`、`dataclasses`、`copy`
  - **内置数据 SDK**：`folio`
- **导入拦截器与绘图禁用**：沙箱引导器在执行用户/Agent 代码前于 `sys.meta_path` 最前端挂载只读白名单 `ImportBlocker`（同样显式拒绝 `matplotlib` / `seaborn` / `ctypes` / `os` 危险调用），并锁定 `sys.meta_path` 防止运行时篡改。

### 3.3 资源配额与超时熔断（第三道防线）
- **内存上限**：通过 `wasmtime::StoreLimitsBuilder` 限制单次沙箱最大线性内存（默认 `512 MB`，可在设置中调整，上限不超过 `1 GB`），防止大矩阵或恶意内存分配导致宿主 OOM。
- **CPU / 死循环熔断**：启用 `Config::epoch_interruption(true)`（配合宿主独立 Ticker 线程每 50ms 递增 epoch）与可选 `consume_fuel`，单次执行默认最长 **30 秒**，超时立即终止并返回明确超时诊断。
- **输出截断**：限制 `stdout` 日志回传长度（如最多 64 KB）及单次 `emit_*` 负载大小（如最多 4 MB），防止海量无意义打印撑爆 Agent 上下文。

---

## 四、同进程内存双工 IPC 协议与内置 `folio` SDK 契约

### 4.1 通信协议设计
- **帧格式**：在 WASI `stdin` / `stdout` 内存流上运行极简二进制帧：`[4-byte little-endian length][UTF-8 JSON header/payload]`（大数据如多只标的 K 线采用**列式数组** `{ "dates": [...], "open": [...], "high": [...], "low": [...], "close": [...], "volume": [...] }` 编码，Python 侧直接 `pd.DataFrame(cols)`，兼顾高吞吐与易解析）。
- **标准输出劫持**：引导器将用户代码中的 `sys.stdout` / `sys.stderr` 重定向至内存缓冲并封装为 `LogFrame`，避免用户的 `print(...)` 破坏 IPC 帧同步。
- **调用预算与安全校验**：Rust Host Bridge 在处理每条 RPC 请求前，校验标的代码格式合法性、限制单次脚本最大数据请求次数（如最多 30 次/次运行）并强制绑定宿主取消令牌（`CancellationToken`）。

### 4.2 内置读取接口（`folio.*`）

所有取数接口全部路由至 Rust 宿主现有的 `FinancialDataProvider` 与 `folio-storage` DAO，自动享受 Keyring 密钥安全、速率限制、本地 SQLite 缓存以及**自动生成 `EvidenceRef`**：

| Python 接口签名 | 返回数据结构 | 说明 |
| :--- | :--- | :--- |
| `folio.get_watchlist()` | `list[dict]` | 获取用户当前自选股列表（代码、备注名称、实时报价摘要） |
| `folio.get_quote(symbol)` | `dict` | 获取单个标的实时报价、涨跌幅与市值 |
| `folio.get_quotes(symbols)` | `dict[str, dict]` | **批量**并发获取多个标的报价（避免 N+1 往返开销） |
| `folio.get_candles(symbol, range="1Y")` | `pandas.DataFrame` | 获取历史日线 OHLCV（支持 `1M`/`3M`/`6M`/`1Y`/`3Y`） |
| `folio.get_candles_batch(symbols, range="1Y")` | `dict[str, pandas.DataFrame]` | **批量**获取多只标的对齐 OHLCV，适合相关性矩阵与组合回测 |
| `folio.get_financials(symbol, period="annual", limit=5)` | `dict[str, pd.DataFrame]` | 获取利润表、资产负债表、现金流量表、核心指标与比率 |
| `folio.get_peers(symbol)` | `pandas.DataFrame` | 获取同业可比公司估值与盈利能力对比矩阵 |
| `folio.get_news(symbol, limit=10)` | `list[dict]` | 获取标的近期新闻摘要与发布时间 |
| `folio.read_artifact(artifact_id)` | `dict` | 读取已持久化研究产物的 JSON/Markdown 内容 |

### 4.3 内置结构化输出接口（纯数据，不画图）

Python 沙箱通过以下接口把计算成果回传给宿主，由 Agent 读取解释并交由前端原生渲染：

| Python 接口签名 | 宿主侧产物与展示映射 |
| :--- | :--- |
| `folio.emit_metrics(title, data: dict)` | 向 Agent 返回精简 KPI 摘要字典；同时可落盘为指标卡片 Artifact，前端以纯黑灰多列 KPI 卡片展示 |
| `folio.emit_table(title, df_or_rows)` | 将 `pandas.DataFrame` 或记录数组转为结构化二维表（限前 N 行安全返回给 Agent，完整数据落盘供前端斑马纹表格渲染） |
| `folio.emit_series(title, x_labels, series: dict[str, list[float]])` | 回传时间序列/分布直方/净值回测曲线数据，前端使用原生 GPUI Canvas 按纯黑灰主题绘制交互式折线/柱状图 |

---

## 五、与现有工作区模块的集成设计

### 5.1 `folio-agent`：沙箱工具、上下文感知与 Skill 扩展
1. **新增 `run_python_analysis` 强类型工具**：
   - 入参：`purpose: String`（分析目的说明）、`code: String`（待执行 Python 脚本）、`save_artifact_title: Option<String>`。
   - 出参（`ToolOutput`）：返回精简后的 `stdout` 摘要、`emitted_metrics`、`emitted_tables`（含列名与前 20 行预览）、`emitted_series` 摘要、自动挂载的 `EvidenceRef` 列表与新生成 `artifact_id`（严禁把万行级原始 DataFrame 全量塞回 LLM 上下文）。
2. **补齐工作区上下文感知工具（与 Python 沙箱相辅相成）**：
   - `get_watchlist`：让 Agent 在不启动 Python 时也能直接读取自选股列表及实时行情；
   - `list_artifacts`：按标的或类型检索历史研究产物（备忘录、对比表、量化分析报告）；
   - `read_artifact`：读取指定历史研究产物正文与证据链，实现跨时间复盘对比（例如“对比上月备忘录评估最新财报变化”）。
3. **新增 / 增强 Skill（`skills/`）**：
   - 新增 `skills/quant-analysis/SKILL.md`（「定量建模」），引导 Agent 在涉及蒙特卡洛、协整/相关性、VaR/夏普比率、因子回归时优先调用 `run_python_analysis`，并附带内置 `folio` SDK 规范示例。

### 5.2 `folio-storage`：证据链绑定与审计追踪
- **自动证据收集**：沙箱运行期间，Rust Host Bridge 为每一次成功的 `folio.get_*` 调用自动构造对应的 `EvidenceRef`（标记来源为 `"FMP"` / `"Watchlist"` 等，并记录接口与时间），在脚本结束生成 `Artifact` 时一并绑定写入 `evidence_refs` 表。
- **审计落库**：每次沙箱执行均写入 `tool_audit_logs`（记录代码哈希/摘要、执行耗时、峰值内存或中断状态、调用了哪些 `folio` 数据接口），保证零明文密钥与完整可审计性。

### 5.3 `folio-desktop`：纯黑灰前端原生展示与设置管理
- **Artifact / 对话结果原生渲染**：
  - 延续纯黑/纯灰 + 圆角矩形风格，在 [artifact_view.rs](file:///data/github/folio/crates/desktop/src/workspace/artifact_view.rs) 中增强对新产物载荷的原生展示：`metrics` 渲染为紧凑 KPI 网格、`table` 渲染为斑马纹可排序/可复制数据表、`series` 渲染为基于 GPUI `canvas` 的交互式多曲线对比图（带十字光标与图例开关）。
- **设置页新增「计算沙箱」状态卡片**（[settings/mod.rs](file:///data/github/folio/crates/desktop/src/settings/mod.rs)）：
  - 显示 `wasi-python` 运行时是否就绪、`.cwasm` 缓存状态与磁盘占用；
  - 提供「检查 / 校验沙箱运行时」「清理缓存」「单次内存上限与超时阈值」以及「自动执行 / 执行前弹窗确认」策略开关（复用 `ApprovalRequest` 事件机制）。

---

## 六、分阶段实施计划（Phase 1–4）

1. **Phase 1：`folio-sandbox` 核心引擎与三重隔离验证**
   - 在 `Cargo.toml` 新增 `crates/sandbox` 并接入 `wasmtime` / `wasmtime-wasi`；
   - 实现 `wasi-python` 运行时加载、`.cwasm` 预编译缓存、`StoreLimits` 与 `epoch_interruption` 熔断、引导器包白名单拦截器；
   - 完成隔离性红队单元测试（确认无法读宿主机文件、无法联网、死循环与 OOM 准确拦截）。
2. **Phase 2：同进程内存 RPC 与内置 `folio` SDK 闭环**
   - 实现内存双工流二进制帧编解码、`print()` 劫持与 `folio.py` SDK；
   - 对接 `FinancialDataProvider`、`WatchlistDao`、`ArtifactDao` 与自动 `EvidenceRef` 采集。
3. **Phase 3：`folio-agent` 工具注册与工作区感知扩展**
   - 注册 `run_python_analysis`、`get_watchlist`、`list_artifacts`、`read_artifact` 工具；
   - 新增 `skills/quant-analysis/SKILL.md` 并更新桌面端 `skill_display_name` 映射与单测；
   - 在无头端到端测试中验证「Agent 调用 Python 拉取自选股并完成定量计算」闭环。
4. **Phase 4：`folio-desktop` 原生前端展示与实机 X11 验收**
   - 为 `ArtifactView` 增加指标卡、结构化数据表与原生序列曲线 Canvas 渲染；
   - 在设置页增加「科学计算沙箱」配置与状态面板（及可选审批弹窗）；
   - 运行 `cargo fmt`、`cargo clippy -- -D warnings`、`cargo test --workspace` 与 `Xvfb` 实机全链路验收。

---

## 七、验收与安全红队测试清单

实施完成后，必须全部通过以下自动化单测与实机验证项：

1. **功能闭环测试**
   - `numpy` + `scipy`：运行 NVDA 1,000 次蒙特卡洛 DCF 模拟，正确产出分位数（P10/P50/P90）与 `emit_metrics` / `emit_series`；
   - `pandas`：通过 `folio.get_watchlist()` + `folio.get_candles_batch(...)` 计算全部自选股近 1 年日收益率相关性矩阵，准确返回给 Agent 并持久化带 `EvidenceRef` 的产物；
   - 三端可构建性检查：确保 `folio-sandbox` 不包含任何 `#[cfg(target_os)]` 破坏跨平台编译的硬编码系统路径或 OS 专属依赖。
2. **安全越权红队测试（必须全部被拦截且宿主稳定运行）**
   - 尝试 `open("/etc/passwd").read()`、`open(folio_db_path).read()`、`os.listdir("/")` → 必须失败（无法读取任何宿主机文件）；
   - 尝试 `import socket; socket.create_connection(("1.1.1.1", 80))` 或 `import urllib.request` → 必须在 Import 拦截层和 WASI 能力层双重失败；
   - 尝试 `import pip` / `import subprocess` / `import ctypes` / `import matplotlib` → 必须被 `ImportBlocker` 拒绝；
   - 尝试 `while True: pass` 死循环 → 必须在超时阈值内被 `epoch_interruption` 精准中断；
   - 尝试分配超大数组 `np.ones((100000, 100000))` → 必须触发 `StoreLimits` OOM 拦截且不拖垮宿主进程；
   - 尝试枚举 `os.environ` → 结果必须为空且绝不包含 FMP 或 LLM API Key。
