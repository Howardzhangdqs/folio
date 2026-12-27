mod agent_panel;
mod agent_view;
mod charts;
mod market_cache;
mod math_render;
mod report_table;
mod services;
mod settings;
mod theme;
mod workspace;

use std::sync::Arc;

use folio_agent::{AgentEvent, BudgetPolicy, LlmProviderKind};
use folio_finance::{
    CandleInterval, FinancialDataProvider, HistoricalPriceRequest, StatementPeriod,
    StatementRequest, Symbol,
};
use gpui_kit::{
    AppContext as _, WindowBounds, WindowDecorations, WindowOptions, bounds,
    component::{ThemeMode, TitleBar},
    point, px, size,
};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use tracing_subscriber::EnvFilter;

use services::AppServices;
use workspace::FolioWorkspace;

gpui_kit::actions!(folio, [Quit]);

fn init_redacted_tracing() {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("info,folio=info,rig=warn,sqlx=warn,reqwest=warn"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(true)
        .try_init();
}

fn run_apply_env_and_verify(services: Arc<AppServices>) -> anyhow::Result<()> {
    let rt = Arc::clone(&services.runtime);
    rt.block_on(async {
        let mut all_ok = true;

        // 1. FMP API Key 写入 OS Keyring + 探测订阅档位 + 真实接口拉取验证
        if let Ok(fmp_key) = std::env::var("FOLIO_FMP_API_KEY")
            && !fmp_key.trim().is_empty()
        {
            println!("=== [1/3] 验证并配置 FMP Stable API Key ===");
            match services.validate_and_save_fmp_key(&fmp_key).await {
                Ok(caps) => {
                    println!(
                        "FMP Key 验证通过并已写入系统凭据库! Tier: {} | 可用端点({}): {:?}",
                        caps.tier.display_name(),
                        caps.available_endpoints.len(),
                        caps.available_endpoints
                    );
                    let cancel = CancellationToken::new();
                    let sym = Symbol::new("NVDA");
                    match services.finance.quote(&sym, cancel.clone()).await {
                        Ok(q) => println!(
                            "  -> NVDA /quote: price={} {}, change={:?} ({:?}%), mcap={:?}",
                            q.price, q.currency, q.change, q.change_percent, q.market_cap
                        ),
                        Err(e) => {
                            println!("  -> NVDA /quote 失败: {e}");
                            all_ok = false;
                        }
                    }
                    match services.finance.company_profile(&sym, cancel.clone()).await {
                        Ok(p) => println!(
                            "  -> NVDA /profile: name={}, sector={:?}, industry={:?}",
                            p.company_name, p.sector, p.industry
                        ),
                        Err(e) => {
                            println!("  -> NVDA /profile 失败: {e}");
                            all_ok = false;
                        }
                    }
                    match services
                        .finance
                        .historical_prices(
                            HistoricalPriceRequest {
                                symbol: sym.clone(),
                                from: None,
                                to: None,
                                interval: CandleInterval::Daily,
                                limit: Some(30),
                            },
                            cancel.clone(),
                        )
                        .await
                    {
                        Ok(c) => println!(
                            "  -> NVDA /historical-price-eod/full: {} bars (latest: {:?})",
                            c.len(),
                            c.last().map(|x| (&x.date, x.close))
                        ),
                        Err(e) => {
                            println!("  -> NVDA /historical-price-eod/full 失败: {e}");
                            all_ok = false;
                        }
                    }
                    match services
                        .finance
                        .income_statements(
                            StatementRequest {
                                symbol: sym,
                                period: StatementPeriod::Annual,
                                limit: 2,
                            },
                            cancel,
                        )
                        .await
                    {
                        Ok(rows) => println!(
                            "  -> NVDA /income-statement: {} rows (latest FY={:?}, rev={:?})",
                            rows.len(),
                            rows.first().and_then(|r| r.fiscal_year),
                            rows.first().and_then(|r| r.revenue)
                        ),
                        Err(e) => {
                            println!("  -> NVDA /income-statement 失败: {e}");
                            all_ok = false;
                        }
                    }
                }
                Err(err) => {
                    println!("FMP Key 验证失败: {err}");
                    all_ok = false;
                }
            }
        }

        // 2. LLM API Key / Base URL / Model 写入 OS Keyring + 三项自检 + 真实 Agent 工具闭环
        if let (Ok(llm_key), Ok(base_url), Ok(model)) = (
            std::env::var("FOLIO_LLM_API_KEY"),
            std::env::var("FOLIO_LLM_BASE_URL"),
            std::env::var("FOLIO_LLM_MODEL"),
        ) {
            println!("=== [2/3] 保存 BYOK AI Provider 并执行三项连接自检 ===");
            let kind = LlmProviderKind::CustomOpenAi;
            services
                .save_llm_provider(
                    kind,
                    model.clone(),
                    Some(base_url.clone()),
                    Some(llm_key.clone()),
                )
                .await
                .map_err(|e| anyhow::anyhow!(e))?;
            println!("AI Provider 配置已保存 (model={model}, base_url={base_url}, 密钥已写入系统凭据库)");

            let report = services
                .test_llm_connection(kind, model.clone(), Some(base_url), Some(llm_key))
                .await;
            println!(
                "  1) Text Generation: {} ({})",
                report.text_generation_ok, report.text_detail
            );
            println!(
                "  2) Streaming Output: {} ({})",
                report.streaming_ok, report.streaming_detail
            );
            println!(
                "  3) Tool Calling: {} ({})",
                report.tool_calling_ok, report.tool_calling_detail
            );
            if !report.all_passed() {
                all_ok = false;
            }

            if report.text_generation_ok && report.tool_calling_ok {
                println!("=== [3/3] 执行真实 RigBackend + FmpProvider 端到端工具闭环 ===");
                let (evt_tx, mut evt_rx) = mpsc::unbounded_channel::<AgentEvent>();
                let log_task = tokio::spawn(async move {
                    while let Some(evt) = evt_rx.recv().await {
                        match evt {
                            AgentEvent::ToolCallStarted(tc) => {
                                println!("  [ToolCallStarted] {}", tc.tool_name);
                            }
                            AgentEvent::ToolCallCompleted(tr) => {
                                println!(
                                    "  [ToolCallCompleted] {} ok={} ({}ms): {}",
                                    tr.tool_name, tr.succeeded, tr.duration_ms, tr.summary
                                );
                            }
                            AgentEvent::UsageUpdated(u) => {
                                println!(
                                    "  [UsageUpdated] total_tokens={}, tool_calls={}",
                                    u.total_tokens, u.tool_calls_used
                                );
                            }
                            _ => {}
                        }
                    }
                });

                let budget = BudgetPolicy {
                    max_turns: 4,
                    max_tool_calls: 6,
                    ..Default::default()
                };

                match services
                    .run_agent_task(
                        format!("verify-{}", uuid::Uuid::new_v4().simple()),
                        "Call `get_quote` for NVDA and summarize its current price and change in one concise Chinese sentence.".to_string(),
                        Vec::new(),
                        Some("NVDA".to_string()),
                        None,
                        budget,
                        evt_tx,
                        CancellationToken::new(),
                    )
                    .await
                {
                    Ok(outcome) => {
                        let _ = log_task.await;
                        println!(
                            "Agent 端到端闭环成功! session={}, tool_calls={}, tokens={}, output={}",
                            outcome.session_id,
                            outcome.tool_calls_used,
                            outcome.tokens_used,
                            outcome.final_text.trim()
                        );
                        if outcome.tool_calls_used == 0 {
                            all_ok = false;
                        }
                    }
                    Err(err) => {
                        let _ = log_task.await;
                        println!("Agent 端到端闭环失败: {err}");
                        all_ok = false;
                    }
                }
            }
        }

        if !all_ok {
            anyhow::bail!("one or more live verification checks failed");
        }
        Ok(())
    })
}

fn run_sandbox_smoke(services: Arc<AppServices>) -> anyhow::Result<()> {
    let rt = Arc::clone(&services.runtime);
    rt.block_on(async {
        let status = services
            .install_sandbox_runtime()
            .await
            .map_err(|e| anyhow::anyhow!(e))?;
        println!(
            "Sandbox ready: v{}, cwasm_cached={}, dir={}",
            status.version,
            status.cwasm_cached,
            status.runtime_dir.display()
        );

        let watchlist = services.load_watchlist().await;
        let primary_sym = watchlist
            .first()
            .map(|w| w.symbol.clone())
            .unwrap_or_else(|| "NVDA".to_string());

        let (evt_tx, mut evt_rx) = mpsc::unbounded_channel();
        let drain_task = tokio::spawn(async move {
            while let Some(ev) = evt_rx.recv().await {
                if let AgentEvent::ArtifactCreated(art) = ev {
                    println!("  [ArtifactCreated] {} ({})", art.title, art.id);
                }
            }
        });

        let kernel_sid = format!("smoke-kernel-{}", uuid::Uuid::new_v4().simple());
        let env = Arc::new(folio_agent::ToolRuntimeEnv {
            session_id: format!("sandbox-smoke-{}", uuid::Uuid::new_v4().simple()),
            kernel_session_id: kernel_sid.clone(),
            finance: Arc::clone(&services.finance) as Arc<dyn FinancialDataProvider>,
            storage: services.storage.clone(),
            sandbox: Arc::clone(&services.sandbox),
            output_store: Arc::clone(&services.output_store),
            workspace_tx: services.workspace_tx.clone(),
            event_tx: evt_tx,
            cancel: CancellationToken::new(),
            budget: BudgetPolicy::default(),
            tool_calls_used: Arc::new(std::sync::atomic::AtomicU32::new(0)),
            created_artifact_ids: Arc::new(std::sync::Mutex::new(Vec::new())),
            approval_gate: Arc::new(folio_agent::tools::AutoApproveGate),
            current_plan: Arc::new(std::sync::Mutex::new(folio_agent::ResearchPlan::default())),
            plan_edited_by_agent: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            session_evidences: Arc::new(std::sync::Mutex::new(Vec::new())),
        });

        let now = folio_storage::now_iso8601();
        folio_storage::SessionDao::new(&services.storage)
            .create(&folio_storage::SessionRecord {
                id: env.session_id.clone(),
                workspace_id: None,
                title: format!("{primary_sym} 蒙特卡洛与自选股定量检验"),
                symbol: Some(primary_sym.clone()),
                skill_name: Some("quant-analysis".to_string()),
                provider_id: Some("sandbox-smoke".to_string()),
                status: folio_storage::SessionStatus::Completed.as_str().to_string(),
                token_budget: 120_000,
                tool_call_budget: 24,
                tokens_used: 0,
                tool_calls_used: 1,
                error_message: None,
                created_at: now.clone(),
                updated_at: now,
            })
            .await?;

        let code = format!(
            r#"
import numpy as np
import pandas as pd
from scipy import stats

wl = folio.get_watchlist()
symbols = [item["symbol"] for item in wl[:5]] or ["{primary_sym}"]
candles = folio.get_candles_batch(symbols, range="6M")
closes = {{}}
for s, df in candles.items():
    if not df.empty:
        closes[s] = df.set_index("date")["close"].pct_change().dropna()

ret_df = pd.DataFrame(closes).dropna()
corr = ret_df.corr().round(4).reset_index().rename(columns={{"index": "Symbol"}})
folio.emit_table("自选股日收益率相关性矩阵 (Python Sandbox 实算)", corr)

rng = np.random.default_rng(2026)
sims = 1000
mu = float(ret_df["{primary_sym}"].mean() * 252) if "{primary_sym}" in ret_df else 0.18
vol = float(ret_df["{primary_sym}"].std() * np.sqrt(252)) if "{primary_sym}" in ret_df else 0.35
paths = np.zeros((sims, 13))
paths[:, 0] = 100.0
dt = 1.0 / 12.0
for t in range(1, 13):
    z = rng.standard_normal(sims)
    paths[:, t] = paths[:, t - 1] * np.exp((mu - 0.5 * vol**2) * dt + vol * np.sqrt(dt) * z)

p10 = np.percentile(paths, 10, axis=0)
p50 = np.percentile(paths, 50, axis=0)
p90 = np.percentile(paths, 90, axis=0)

folio.emit_metrics("{primary_sym} 12M 蒙特卡洛路径统计 (N=1000)", {{
    "年化均值收益": f"{{mu*100:.2f}}%",
    "年化波动率": f"{{vol*100:.2f}}%",
    "期末P10净值": round(float(p10[-1]), 2),
    "期末P50中位净值": round(float(p50[-1]), 2),
    "期末P90净值": round(float(p90[-1]), 2),
    "分布偏度": round(float(stats.skew(paths[:, -1])), 3),
}})

x_labels = [f"M{{i}}" for i in range(13)]
folio.emit_series("{primary_sym} 蒙特卡洛未来12个月净值分位路径", x_labels, {{
    "P90 乐观": p90.round(2).tolist(),
    "P50 中性": p50.round(2).tolist(),
    "P10 悲观": p10.round(2).tolist(),
}})
"#
        );

        let out = folio_agent::tools::sandbox_tools::run_python_analysis(
            Arc::clone(&env),
            folio_agent::tools::sandbox_tools::RunPythonAnalysisInput {
                title: format!("{primary_sym} 蒙特卡洛仿真与自选股相关性检验"),
                symbol: Some(primary_sym.clone()),
                code,
                rationale: Some("生成实机演示与视觉验收用 QuantAnalysis 产物".to_string()),
                save_artifact: Some(true),
                reset_kernel: None,
            },
        )
        .await
        .map_err(|e| anyhow::anyhow!(e))?;

        // Cell 2: 直接在同一个持久内核中复用上一步留存的 ret_df 与 paths，无需重新取数
        let followup_code = format!(
            r#"
assert "ret_df" in globals() and "paths" in globals(), "persistent vars missing"
sharpe = float((ret_df["{primary_sym}"].mean() * 252) / max(ret_df["{primary_sym}"].std() * np.sqrt(252), 1e-8))
folio.emit_metrics("{primary_sym} 增量续算 (复用 Cell #1 内存)", {{
    "复用内存变量数": len(folio.vars()),
    "年化夏普估计": round(sharpe, 3),
    "期末均值": round(float(paths[:, -1].mean()), 2),
}})
"#
        );
        let out2 = folio_agent::tools::sandbox_tools::run_python_analysis(
            env,
            folio_agent::tools::sandbox_tools::RunPythonAnalysisInput {
                title: format!("{primary_sym} 增量夏普续算 (复用持久内核)"),
                symbol: Some(primary_sym),
                code: followup_code,
                rationale: Some("验证持久内核跨 Cell 内存复用与证据链继承".to_string()),
                save_artifact: Some(false),
                reset_kernel: None,
            },
        )
        .await
        .map_err(|e| anyhow::anyhow!(e))?;

        let _ = drain_task.await;
        println!("Sandbox smoke cell 1 summary: {}", out.summary);
        println!("Sandbox smoke cell 2 summary: {}", out2.summary);
        Ok(())
    })
}

fn main() -> anyhow::Result<()> {
    init_redacted_tracing();

    // 单一全局 Tokio Runtime 与 SQLite/Keyring/FMP/Agent 基础设施初始化
    let services = AppServices::bootstrap()?;

    if std::env::args().any(|a| a == "--apply-env-and-verify") {
        return run_apply_env_and_verify(services);
    }
    if std::env::args().any(|a| a == "--run-sandbox-smoke") {
        return run_sandbox_smoke(services);
    }

    gpui_kit::application()
        .with_assets(theme::FolioAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            theme::apply_folio_theme(ThemeMode::Dark, cx);

            cx.on_action(|_: &Quit, cx| {
                cx.quit();
            });

            let window_bounds = bounds(point(px(60.0), px(40.0)), size(px(1480.0), px(900.0)));
            let mut titlebar = TitleBar::title_bar_options();
            titlebar.title = Some("Folio".into());
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(window_bounds)),
                window_decorations: Some(WindowDecorations::Client),
                titlebar: Some(titlebar),
                ..TitleBar::window_options()
            };

            let services_for_window = services.clone();
            if let Err(err) = gpui_kit::open_window(options, cx, move |window, cx| {
                cx.new(|cx| FolioWorkspace::new(services_for_window, window, cx))
            }) {
                tracing::error!(error = %err, "Failed to open Folio main window");
            }
        });

    Ok(())
}
