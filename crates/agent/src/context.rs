use folio_sandbox::{KernelReleaseNotice, KernelStateSnapshot};
use folio_storage::WorkspaceFileRecord;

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

/// 构建带会话级持久化 Python 内核状态与释放通告的系统提示词（单 Skill 兼容包装）。
pub fn build_system_preamble_with_kernel(
    active_symbol: Option<&str>,
    watchlist_symbols: &[String],
    skill: Option<&ResearchSkill>,
    kernel_ctx: Option<&KernelPromptContext>,
) -> String {
    let matched: Vec<&ResearchSkill> = skill.into_iter().collect();
    build_system_preamble_with_skills(active_symbol, watchlist_symbols, &matched, &[], kernel_ctx)
}

/// 构建多 Skill 协同注入、渐进目录披露与完整研究闭环指引的系统提示词（无导入文件兼容包装）。
pub fn build_system_preamble_with_skills(
    active_symbol: Option<&str>,
    watchlist_symbols: &[String],
    matched_skills: &[&ResearchSkill],
    all_skills: &[ResearchSkill],
    kernel_ctx: Option<&KernelPromptContext>,
) -> String {
    build_system_preamble_with_context(
        active_symbol,
        watchlist_symbols,
        matched_skills,
        all_skills,
        kernel_ctx,
        &[],
    )
}

/// 构建多 Skill 协同注入、渐进目录披露、Python 内核状态与用户导入研究文件清单的系统提示词。
pub fn build_system_preamble_with_context(
    active_symbol: Option<&str>,
    watchlist_symbols: &[String],
    matched_skills: &[&ResearchSkill],
    all_skills: &[ResearchSkill],
    kernel_ctx: Option<&KernelPromptContext>,
    workspace_files: &[WorkspaceFileRecord],
) -> String {
    let mut sections = vec![
        "You are Folio Research Agent, an institutional-grade equity research analyst running inside a Local-first native Rust desktop workstation."
            .to_string(),
        "Core workflow (Plan -> Gather -> Compute -> Verify -> Synthesize) & strict rules:\n\
         1. Always call strongly-typed financial tools (`get_quote`, `get_income_statement`, `calculate_dcf`, `create_research_report`, etc.) for data and deterministic calculations. Never fabricate numbers.\n\
         2. Use `get_watchlist`, `list_artifacts`, and `read_artifact` to inspect saved tickers and prior workspace artifacts instead of guessing.\n\
         3. For custom quantitative modeling, Monte Carlo simulation, regression, or portfolio math, use `run_python_analysis` (persistent Wasm sandbox with numpy/scipy/pandas/statsmodels/sklearn and built-in `folio` SDK). Reuse live kernel variables instead of re-fetching.\n\
         4. Large tool outputs (>12 KiB) are offloaded to disk and replaced with `[STORED OUTPUT ref=\"out-N\" ...]` previews; use `output_query` (`wc`, `head`, `tail`, `lines`, `grep`, `json_path`) to inspect slices, or keep `get_historical_prices` referenced by `dataset_id`.\n\
         5. When user-imported local files exist in the workspace, inspect them via `list_workspace_files` and `query_workspace_file` (`info`, `json_path`, `json_search`, `grep`, `lines`) or `folio.read_workspace_file(file_id, as_json=True)` inside Python; strictly respect each file's coverage window and quality notices (e.g. `reference_only` mentions are not confirmed supply contracts).\n\
         6. VERIFY before synthesizing: cross-check units (DCF rates must be decimals like `0.095`, never `9.5`), reporting periods, signs, and cash-flow conversion: `FCF / Net Income`. If an endpoint is empty or unauthorized, explicitly mark it unavailable.\n\
         7. Distinguish `LiveQuote`, `HistoricalFiling`, `ModelEstimate`, and `UserAssumption`. Persist formal conclusions with `create_research_report` citing exact values matching tool outputs so evidence reconciliation passes cleanly.\n\
         8. Maintain the preset Todo List via `update_todo_list` (`pending`, `in_progress`, `done`, `skipped`, `failed`) and briefly state your immediate intent in 1-2 sentences before tool calls."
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
    if !workspace_files.is_empty() {
        ws_ctx.push_str("- Imported local research files (readable via `query_workspace_file` or `folio.read_workspace_file`):\n");
        for file in workspace_files.iter().take(12) {
            let schema_tag = file
                .schema_hint
                .as_deref()
                .map(|s| format!(" schema={s}"))
                .unwrap_or_default();
            ws_ctx.push_str(&format!(
                "  * [{}] {} ({} bytes, {} lines{}): {}\n",
                file.id, file.name, file.size_bytes, file.line_count, schema_tag, file.summary
            ));
        }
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

    if !matched_skills.is_empty() {
        for sk in matched_skills {
            sections.push(format!(
                "Active Research Skill (`{}` — {}):\n{}",
                sk.id, sk.description, sk.instructions
            ));
        }
    } else if !all_skills.is_empty() {
        // 渐进目录披露：通用请求不注入全量方法论，仅提供紧凑技能索引供参考
        let mut catalog = String::from("Available Research Methodologies (summary index):\n");
        for sk in all_skills {
            catalog.push_str(&format!("- `{}`: {}\n", sk.id, sk.description));
        }
        sections.push(catalog);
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

#[cfg(test)]
mod tests {
    use crate::skills::SkillsRegistry;

    #[test]
    fn system_preamble_and_skills_avoid_upstream_waf_token() {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let registry = SkillsRegistry::load_default(Some(&root));
        let skills = registry.list();
        let skill_refs: Vec<&_> = skills.iter().collect();
        let prompt = super::build_system_preamble_with_skills(
            Some("NVDA"),
            &["NVDA".to_string()],
            &skill_refs,
            skills,
            None,
        );
        let lower = prompt.to_ascii_lowercase();
        assert!(
            !lower.contains("version(") && !lower.contains("version ("),
            "system prompt must not contain `version (` sequence, which triggers the upstream gateway WAF"
        );
        for sk in skills {
            let sk_lower = sk.instructions.to_ascii_lowercase();
            assert!(
                !sk_lower.contains("version(") && !sk_lower.contains("version ("),
                "skill `{}` contains upstream WAF trigger sequence `version (`",
                sk.id
            );
        }
    }
}
