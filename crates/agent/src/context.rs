use folio_sandbox::{KernelReleaseNotice, KernelStateSnapshot};

use crate::skills::ResearchSkill;

/// 会话级持久 Python 内核的提示上下文（存活变量清单 + 内核释放系统通告）。
#[derive(Debug, Clone)]
pub struct KernelPromptContext {
    pub state: KernelStateSnapshot,
    pub pending_release: Option<KernelReleaseNotice>,
}

/// 构建注入 Workspace 上下文、Skill 指南、Python 内核状态与溯源铁律的系统提示词。
pub fn build_system_preamble(
    active_symbol: Option<&str>,
    watchlist_symbols: &[String],
    skill: Option<&ResearchSkill>,
) -> String {
    build_system_preamble_with_kernel(active_symbol, watchlist_symbols, skill, None)
}

/// 构建带会话级持久化 Python 内核状态与释放通告的系统提示词。
pub fn build_system_preamble_with_kernel(
    active_symbol: Option<&str>,
    watchlist_symbols: &[String],
    skill: Option<&ResearchSkill>,
    kernel_ctx: Option<&KernelPromptContext>,
) -> String {
    let mut sections = vec![
        "You are Folio Research Agent, an institutional-grade equity research analyst running inside a Local-first native Rust desktop workstation."
            .to_string(),
        "Core rules:\n\
         1. Always call the strongly-typed financial tools (`get_quote`, `get_income_statement`, `calculate_dcf`, `create_research_report`, etc.) for data and deterministic calculations. Never fabricate numbers.\n\
         2. Use `get_watchlist`, `list_artifacts`, and `read_artifact` to inspect the user's saved tickers and prior workspace artifacts instead of guessing.\n\
         3. For custom quantitative modeling, Monte Carlo simulation, statistical regression, or multi-stock portfolio math, use `run_python_analysis` (pre-installed numpy, scipy, pandas, statsmodels, sklearn inside a persistent session-scoped Wasm sandbox kernel).\n\
         4. Built-in `folio` SDK quick reference: `folio.get_watchlist()`, `folio.get_quote(symbol)`, `folio.get_candles(symbol, range=\"1Y\", days=None, limit=None)`, `folio.get_candles_batch(symbols, range=\"1Y\", days=None, limit=None)`, `folio.get_financials(symbol, period=\"annual\", limit=5)`, `folio.read_artifact(id)`, `folio.load_artifact_tables(id)`, `folio.emit_metrics/emit_table/emit_series`, `folio.vars()`, `folio.release(...)`, `folio.clear()`, `folio.close()`.\n\
         5. The Python sandbox persists variables across calls in the current conversation until explicitly released. Prefer reusing existing kernel variables instead of re-fetching data or recomputing from scratch.\n\
         6. Large tool outputs (>12 KiB) are stored to disk automatically and replaced with `[STORED OUTPUT ref=\"out-N\" ...]` previews. Use `output_query` (`wc`, `head`, `tail`, `lines`, `grep`, `json_path`) to inspect only the slice you need, or read `dataset_ref` artifacts directly inside `run_python_analysis` via `folio.read_artifact(id)`.\n\
         7. If an endpoint returns unauthorized or empty data, state clearly that the data is unavailable.\n\
         8. Distinguish live spot quotes, historical filings, deterministic model estimates, and user assumptions.\n\
         9. Keep `get_historical_prices` datasets referenced by `dataset_id` rather than dumping raw OHLCV arrays.\n\
         10. Persist formal conclusions with `create_research_report` including verifiable evidence citations.\n\
         11. A task-type-specific Todo List is pre-populated in the workspace. Actively maintain it via `update_todo_list` (mark steps `in_progress`/`done`/`skipped`, or add/revise steps when new findings require) and briefly tell the user your immediate intent in 1-2 sentences before invoking tools so the execution timeline stays clear."
            .to_string(),
    ];

    let mut ws_ctx = String::from("Workspace context:\n");
    if let Some(sym) = active_symbol {
        ws_ctx.push_str(&format!("- Active chart/research ticker: {sym}\n"));
    }
    if !watchlist_symbols.is_empty() {
        ws_ctx.push_str(&format!(
            "- Watchlist tickers: {}\n",
            watchlist_symbols.join(", ")
        ));
    }
    sections.push(ws_ctx);

    if let Some(kctx) = kernel_ctx {
        if let Some(notice) = kctx.pending_release.as_ref().filter(|_| !kctx.state.alive) {
            let vars_text = if notice.previous_variables.is_empty() {
                "none".to_string()
            } else {
                notice.previous_variables.join(", ")
            };
            sections.push(format!(
                "[SYSTEM NOTICE — Python Sandbox Kernel Released]\n\
                 The persistent Python kernel for this conversation (`{}`) was released and destroyed.\n\
                 - Release reason: `{}` ({})\n\
                 - Detail: {}\n\
                 - Cleared variables: {}\n\
                 IMPORTANT: All prior in-memory Python objects from earlier turns are GONE. Do NOT reference those old variable names directly without re-computing or reloading them via `folio.get_*` / `folio.load_artifact_tables(artifact_id)`.",
                kctx.state.session_id,
                notice.reason.as_str(),
                notice.reason.label_zh(),
                notice.detail,
                vars_text,
            ));
        } else if kctx.state.alive {
            let used_mb = kctx.state.memory_bytes as f64 / (1024.0 * 1024.0);
            let mut k_sec = format!(
                "Python Sandbox Persistent Kernel (Session Active):\n\
                 - Kernel session: `{}` | Executed cells: {} | Memory: {:.1} / {} MB\n",
                kctx.state.session_id, kctx.state.cell_index, used_mb, kctx.state.memory_limit_mb
            );
            if let Some(warn) = &kctx.state.warning {
                k_sec.push_str(&format!("- Memory Warning: {warn}\n"));
            }
            if kctx.state.variables.is_empty() {
                k_sec.push_str("- Live persistent variables: none yet\n");
            } else {
                k_sec.push_str(
                    "- Live persistent variables (directly reusable in `run_python_analysis`):\n",
                );
                for v in &kctx.state.variables {
                    let shape_part = v
                        .shape
                        .as_deref()
                        .map(|s| format!(" shape={s}"))
                        .unwrap_or_default();
                    let cols_part = if v.columns.is_empty() {
                        String::new()
                    } else {
                        format!(" cols=[{}]", v.columns.join(", "))
                    };
                    k_sec.push_str(&format!(
                        "  * `{}`: {}{}{}\n",
                        v.name, v.type_name, shape_part, cols_part
                    ));
                }
            }
            k_sec.push_str(
                "- Guidance: Reuse these live variables directly; call `folio.release(\"var_name\")` to free unused large arrays or `folio.close()` only when the user asks to free the entire kernel.",
            );
            sections.push(k_sec);
        }
    }

    if let Some(sk) = skill {
        sections.push(format!(
            "Active Research Skill (`{}` — {}):\n{}",
            sk.id, sk.description, sk.instructions
        ));
    }

    sections.join("\n\n")
}

/// 在接近上下文预算时按最近轮次保留历史消息，防止超出模型窗口。
pub fn truncate_history_to_char_budget(
    history: &[(String, String)],
    max_chars: usize,
) -> Vec<(String, String)> {
    let mut kept = Vec::new();
    let mut used = 0usize;
    for (role, text) in history.iter().rev() {
        let len = role.len() + text.len();
        if used + len > max_chars && !kept.is_empty() {
            break;
        }
        used += len;
        kept.push((role.clone(), text.clone()));
    }
    kept.reverse();
    kept
}
