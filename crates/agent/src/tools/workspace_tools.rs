use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use folio_finance::{DataOriginKind, EvidenceRef, Symbol};
use folio_storage::{ArtifactDao, ArtifactKind, DEFAULT_WATCHLIST_ID, WatchlistDao};

use crate::models::{ToolOutput, WorkspaceCommand};
use crate::tools::{ToolRuntimeEnv, make_evidence};

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreateChartInput {
    /// 标准股票代码（例如 `"NVDA"`）
    pub symbol: String,
    /// 可选叠加技术指标列表（如 `["SMA20", "SMA50"]`）
    #[serde(default)]
    pub indicators: Option<Vec<String>>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct EvidenceItemInput {
    /// 指标名称（需与工具返回一致，如 `"revenue"`, `"spot_price"`, `"dcf_implied_share_price"`）
    pub metric: String,
    /// 报告中引用的精确数值文本（如 `"130500000000"` 或 `"$152.40"`）
    pub value: String,
    /// 货币代码（如 `"USD"`, `"HKD"`, `"CNY"`）
    #[serde(default)]
    pub currency: Option<String>,
    /// 报告期（如 `"FY"`, `"Q4"`, `"SPOT"`, `"10Y"`）
    #[serde(default)]
    pub period: Option<String>,
    /// 财年整数（如 `2025`）
    #[serde(default)]
    pub fiscal_year: Option<i32>,
    /// 计算公式说明（确定性模型或比率推导）
    #[serde(default)]
    pub formula: Option<String>,
    /// 数据来源（默认自动从会话工具证据匹配）
    #[serde(default)]
    pub source: Option<String>,
    /// 数据端点（默认自动从会话工具证据匹配）
    #[serde(default)]
    pub endpoint: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreateResearchReportInput {
    /// 研究主标的代码（例如 `"NVDA"`）
    pub symbol: String,
    /// 结构化研报标题
    pub title: String,
    /// 完整 Markdown 研报正文
    pub markdown_body: String,
    /// 声明绑定的可核验数据证据清单（将与当轮工具真实证据自动对账）
    #[serde(default)]
    pub evidence: Option<Vec<EvidenceItemInput>>,
}

/// 自选股操作类型。
#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WatchlistActionInput {
    Add,
    #[serde(alias = "delete")]
    Remove,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UpdateWatchlistInput {
    /// 操作动作：`add` 或 `remove`
    pub action: WatchlistActionInput,
    /// 标准股票代码
    pub symbol: String,
    /// 可选公司展示名称（新增时若不填则自动拉取）
    #[serde(default)]
    pub display_name: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetWatchlistInput {}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListArtifactsInput {
    /// 可选按股票代码过滤
    #[serde(default)]
    pub symbol: Option<String>,
    /// 最大返回条数（范围 `1..=50`，默认 20）
    #[serde(default)]
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ReadArtifactInput {
    /// 工作区产物 ID（如 `"art-..."`）
    pub artifact_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EvidenceConflict {
    pub metric: String,
    pub period: Option<String>,
    pub claimed_value: String,
    pub verified_value: String,
    pub verified_source: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct EvidenceReconciliationReport {
    pub verified_count: usize,
    pub auto_attached_count: usize,
    pub user_assumption_count: usize,
    pub unverified_claims: Vec<String>,
    pub conflicts: Vec<EvidenceConflict>,
}

pub async fn run_create_chart(
    env: Arc<ToolRuntimeEnv>,
    input: CreateChartInput,
) -> Result<ToolOutput, String> {
    let sym = Symbol::new(&input.symbol);
    let indicators = input
        .indicators
        .unwrap_or_else(|| vec!["SMA20".to_string(), "SMA50".to_string()]);

    let artifact_id = env
        .persist_artifact(
            Some(sym.as_str()),
            ArtifactKind::ChartSpec,
            &format!("{} Technical Chart", sym.as_str()),
            json!({
                "symbol": sym.as_str(),
                "indicators": indicators,
            }),
            None,
            &[],
        )
        .await?;

    let _ = env.workspace_tx.send(WorkspaceCommand::OpenChart {
        symbol: sym.0.clone(),
        indicators: indicators.clone(),
    });

    Ok(ToolOutput {
        summary: format!(
            "Opened {} native candlestick chart with overlays {:?}",
            sym.0, indicators
        ),
        artifact_ids: vec![artifact_id],
        evidence: Vec::new(),
        structured_data: json!({
            "symbol": sym.0,
            "indicators": indicators,
        }),
    })
}

pub async fn run_create_research_report(
    env: Arc<ToolRuntimeEnv>,
    input: CreateResearchReportInput,
) -> Result<ToolOutput, String> {
    let sym = Symbol::new(&input.symbol);
    let session_pool: Vec<EvidenceRef> = env
        .session_evidences
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default();

    let (evidence_refs, reconciliation) = reconcile_report_evidence(
        sym.as_str(),
        input.evidence.unwrap_or_default(),
        &session_pool,
    );

    let artifact_id = env
        .persist_artifact(
            Some(sym.as_str()),
            ArtifactKind::ResearchReport,
            &input.title,
            json!({
                "symbol": sym.as_str(),
                "title": input.title,
                "evidence_count": evidence_refs.len(),
                "reconciliation": reconciliation,
            }),
            Some(input.markdown_body),
            &evidence_refs,
        )
        .await?;

    if let Err(err) = ArtifactDao::new(&env.storage)
        .attach_supporting_to_report(
            &artifact_id,
            Some(&env.session_id),
            Some(&env.kernel_session_id),
            Some(sym.as_str()),
        )
        .await
    {
        tracing::warn!(
            report_id = %artifact_id,
            error = %err,
            "绑定报告支撑产物证据链失败"
        );
    }

    let _ = env.workspace_tx.send(WorkspaceCommand::OpenArtifact {
        artifact_id: artifact_id.clone(),
        title: input.title.clone(),
    });

    let mut summary = format!(
        "Saved research report `{}` (id: `{artifact_id}`) with {} traceable evidence citations (verified={}, unverified={}, conflicts={})",
        input.title,
        evidence_refs.len(),
        reconciliation.verified_count + reconciliation.auto_attached_count,
        reconciliation.unverified_claims.len(),
        reconciliation.conflicts.len(),
    );

    if !reconciliation.conflicts.is_empty() {
        let preview: Vec<String> = reconciliation
            .conflicts
            .iter()
            .take(3)
            .map(|c| {
                format!(
                    "{}: claimed `{}` vs verified `{}` ({})",
                    c.metric, c.claimed_value, c.verified_value, c.verified_source
                )
            })
            .collect();
        summary.push_str(&format!(
            " [RECONCILIATION WARNING: numeric conflict(s) detected: {} — verify and align report figures with tool outputs]",
            preview.join("; ")
        ));
    }

    Ok(ToolOutput {
        summary,
        artifact_ids: vec![artifact_id],
        evidence: evidence_refs,
        structured_data: json!({
            "symbol": sym.as_str(),
            "title": input.title,
            "reconciliation": reconciliation,
        }),
    })
}

/// 将模型传入的声明证据与当轮真实工具证据池严格对账，禁止静默覆盖数值冲突。
pub(crate) fn reconcile_report_evidence(
    symbol: &str,
    items: Vec<EvidenceItemInput>,
    session_pool: &[EvidenceRef],
) -> (Vec<EvidenceRef>, EvidenceReconciliationReport) {
    let mut evidence_refs: Vec<EvidenceRef> = Vec::new();
    let mut seen_keys = std::collections::HashSet::<String>::new();
    let mut report = EvidenceReconciliationReport::default();

    for item in items {
        let is_user_assumption = item.source.as_deref().is_some_and(|s| s.contains("User"))
            || item
                .endpoint
                .as_deref()
                .is_some_and(|e| e.contains("assumption"));

        let candidates = find_candidate_session_evidences(
            session_pool,
            symbol,
            &item.metric,
            item.period.as_deref(),
        );

        if let Some(matched_same_value) = candidates
            .iter()
            .copied()
            .find(|ev| values_reconcile(&item.value, &ev.value_text))
        {
            report.verified_count += 1;
            let ev = EvidenceRef {
                id: uuid::Uuid::new_v4().to_string(),
                symbol: matched_same_value.symbol.clone(),
                metric: matched_same_value.metric.clone(),
                value_text: matched_same_value.value_text.clone(),
                currency: item
                    .currency
                    .or_else(|| matched_same_value.currency.clone()),
                period: item.period.or_else(|| matched_same_value.period.clone()),
                fiscal_year: item.fiscal_year.or(matched_same_value.fiscal_year),
                formula: item.formula.or_else(|| matched_same_value.formula.clone()),
                source: matched_same_value.source.clone(),
                endpoint: matched_same_value.endpoint.clone(),
                origin_kind: matched_same_value.origin_kind.clone(),
                retrieved_at: matched_same_value.retrieved_at,
            };
            let key = evidence_dedup_key(&ev);
            if seen_keys.insert(key) {
                evidence_refs.push(ev);
            }
        } else if let Some(conflicting_ev) = candidates.first().copied()
            && !is_user_assumption
        {
            // 发现指标命中但数值明显冲突：绝不静默覆盖，记录冲突并标出审计警告。
            report.conflicts.push(EvidenceConflict {
                metric: item.metric.clone(),
                period: item
                    .period
                    .clone()
                    .or_else(|| conflicting_ev.period.clone()),
                claimed_value: item.value.clone(),
                verified_value: conflicting_ev.value_text.clone(),
                verified_source: format!("{} ({})", conflicting_ev.source, conflicting_ev.endpoint),
            });

            let conflict_ev = make_evidence(
                symbol,
                &item.metric,
                item.value,
                item.currency,
                item.period,
                item.fiscal_year,
                item.formula,
                "Agent Synthesis (Conflict)",
                "reconciliation-conflict",
                DataOriginKind::ModelEstimate,
            );
            let c_key = evidence_dedup_key(&conflict_ev);
            if seen_keys.insert(c_key) {
                evidence_refs.push(conflict_ev);
            }

            // 同时保留真实工具证据对照
            let real_key = evidence_dedup_key(conflicting_ev);
            if seen_keys.insert(real_key) {
                let mut cloned = conflicting_ev.clone();
                cloned.id = uuid::Uuid::new_v4().to_string();
                evidence_refs.push(cloned);
            }
        } else if is_user_assumption {
            report.user_assumption_count += 1;
            let ev = make_evidence(
                symbol,
                &item.metric,
                item.value,
                item.currency,
                item.period,
                item.fiscal_year,
                item.formula,
                item.source.as_deref().unwrap_or("User Assumption"),
                item.endpoint.as_deref().unwrap_or("user-assumption"),
                DataOriginKind::UserAssumption,
            );
            let key = evidence_dedup_key(&ev);
            if seen_keys.insert(key) {
                evidence_refs.push(ev);
            }
        } else {
            report
                .unverified_claims
                .push(format!("{}={}", item.metric, item.value));
            let ev = make_evidence(
                symbol,
                &item.metric,
                item.value,
                item.currency,
                item.period,
                item.fiscal_year,
                item.formula,
                item.source.as_deref().unwrap_or("Agent Synthesis"),
                item.endpoint.as_deref().unwrap_or("research-synthesis"),
                DataOriginKind::ModelEstimate,
            );
            let key = evidence_dedup_key(&ev);
            if seen_keys.insert(key) {
                evidence_refs.push(ev);
            }
        }
    }

    // 自动补录本次会话中针对同一标的已验证的底层数据与计算证据（上限补足至 24 条，去重）
    for real_ev in session_pool
        .iter()
        .filter(|e| e.symbol.eq_ignore_ascii_case(symbol))
    {
        if evidence_refs.len() >= 24 {
            break;
        }
        let key = evidence_dedup_key(real_ev);
        if seen_keys.insert(key) {
            let mut cloned = real_ev.clone();
            cloned.id = uuid::Uuid::new_v4().to_string();
            evidence_refs.push(cloned);
            report.auto_attached_count += 1;
        }
    }

    (evidence_refs, report)
}

pub async fn run_update_watchlist(
    env: Arc<ToolRuntimeEnv>,
    input: UpdateWatchlistInput,
) -> Result<ToolOutput, String> {
    let sym = Symbol::new(&input.symbol);
    let dao = WatchlistDao::new(&env.storage);
    dao.ensure_default_watchlist()
        .await
        .map_err(|e| e.to_string())?;

    let (action_str, msg) = match input.action {
        WatchlistActionInput::Remove => {
            let removed = dao
                .remove_symbol(DEFAULT_WATCHLIST_ID, sym.as_str())
                .await
                .map_err(|e| e.to_string())?;
            let text = if removed {
                format!("Removed {} from watchlist", sym.as_str())
            } else {
                format!("{} was not in watchlist", sym.as_str())
            };
            ("remove", text)
        }
        WatchlistActionInput::Add => {
            let mut display = input.display_name;
            let mut exchange = None;
            if display.is_none()
                && let Ok(prof) = env.finance.company_profile(&sym, env.cancel.clone()).await
            {
                display = Some(prof.company_name);
                exchange = prof.exchange;
            }
            dao.add_symbol(
                DEFAULT_WATCHLIST_ID,
                sym.as_str(),
                display.as_deref(),
                exchange.as_deref(),
            )
            .await
            .map_err(|e| e.to_string())?;
            ("add", format!("Added {} to watchlist", sym.as_str()))
        }
    };

    let _ = env.workspace_tx.send(WorkspaceCommand::RefreshWatchlist);

    Ok(ToolOutput {
        summary: msg,
        artifact_ids: Vec::new(),
        evidence: Vec::new(),
        structured_data: json!({
            "action": action_str,
            "symbol": sym.as_str(),
        }),
    })
}

pub async fn run_get_watchlist(
    env: Arc<ToolRuntimeEnv>,
    _input: GetWatchlistInput,
) -> Result<ToolOutput, String> {
    let dao = WatchlistDao::new(&env.storage);
    dao.ensure_default_watchlist()
        .await
        .map_err(|e| e.to_string())?;
    let items = dao
        .list_items(DEFAULT_WATCHLIST_ID)
        .await
        .map_err(|e| e.to_string())?;
    let symbols: Vec<String> = items.iter().map(|i| i.symbol.clone()).collect();
    let rows: Vec<_> = items
        .into_iter()
        .map(|i| {
            json!({
                "symbol": i.symbol,
                "display_name": i.display_name,
                "exchange": i.exchange,
                "added_at": i.added_at,
            })
        })
        .collect();

    Ok(ToolOutput {
        summary: if symbols.is_empty() {
            "User watchlist is currently empty.".to_string()
        } else {
            format!(
                "User watchlist contains {} symbols: {}",
                symbols.len(),
                symbols.join(", ")
            )
        },
        artifact_ids: Vec::new(),
        evidence: Vec::new(),
        structured_data: json!({
            "symbols": symbols,
            "items": rows,
        }),
    })
}

pub async fn run_list_artifacts(
    env: Arc<ToolRuntimeEnv>,
    input: ListArtifactsInput,
) -> Result<ToolOutput, String> {
    let dao = ArtifactDao::new(&env.storage);
    let limit = input.limit.unwrap_or(20).clamp(1, 50) as i64;
    let items = match input
        .symbol
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(sym) => dao
            .list_by_symbol(sym)
            .await
            .map_err(|e| e.to_string())?
            .into_iter()
            .take(limit as usize)
            .collect(),
        None => dao.list_recent(limit).await.map_err(|e| e.to_string())?,
    };

    let summaries: Vec<_> = items
        .iter()
        .map(|a| {
            json!({
                "id": a.id,
                "symbol": a.symbol,
                "kind": a.kind,
                "title": a.title,
                "updated_at": a.updated_at,
            })
        })
        .collect();

    Ok(ToolOutput {
        summary: format!("Found {} saved workspace artifacts", summaries.len()),
        artifact_ids: Vec::new(),
        evidence: Vec::new(),
        structured_data: json!({
            "artifacts": summaries,
        }),
    })
}

pub async fn run_read_artifact(
    env: Arc<ToolRuntimeEnv>,
    input: ReadArtifactInput,
) -> Result<ToolOutput, String> {
    let id = input.artifact_id.trim();
    if id.is_empty() {
        return Err("`artifact_id` cannot be empty".to_string());
    }
    let dao = ArtifactDao::new(&env.storage);
    let rec = dao
        .get(id)
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("Artifact `{id}` not found"))?;

    let content: serde_json::Value = serde_json::from_str(&rec.content_json)
        .unwrap_or_else(|_| serde_json::Value::String(rec.content_json.clone()));
    let md_preview: Option<String> = rec
        .markdown_body
        .as_deref()
        .map(|m| m.chars().take(6000).collect());

    let summary = if rec.kind == "dataset_ref" {
        format!(
            "Loaded artifact `{}` ({}, kind=dataset_ref). Hint: to run Python math over full candle arrays without inflating context, call `folio.read_artifact(\"{}\")` or `folio.get_candles(..., limit=...)` inside `run_python_analysis`.",
            rec.title, rec.id, rec.id
        )
    } else {
        format!(
            "Loaded artifact `{}` ({}, kind={})",
            rec.title, rec.id, rec.kind
        )
    };

    Ok(ToolOutput {
        summary,
        artifact_ids: vec![rec.id.clone()],
        evidence: Vec::new(),
        structured_data: json!({
            "id": rec.id,
            "symbol": rec.symbol,
            "kind": rec.kind,
            "title": rec.title,
            "content": content,
            "markdown_body": md_preview,
            "updated_at": rec.updated_at,
        }),
    })
}

fn find_candidate_session_evidences<'a>(
    pool: &'a [EvidenceRef],
    symbol: &str,
    metric: &str,
    period: Option<&str>,
) -> Vec<&'a EvidenceRef> {
    let norm_metric = normalize_metric_key(metric);
    let mut exact = Vec::new();
    let mut fuzzy = Vec::new();

    for ev in pool.iter().rev() {
        if !ev.symbol.eq_ignore_ascii_case(symbol) {
            continue;
        }
        let ev_metric = normalize_metric_key(&ev.metric);
        let metric_match = ev_metric == norm_metric
            || (!norm_metric.is_empty()
                && !ev_metric.is_empty()
                && (ev_metric.contains(&norm_metric) || norm_metric.contains(&ev_metric)));
        if !metric_match {
            continue;
        }
        match (
            period.map(str::trim).filter(|s| !s.is_empty()),
            ev.period.as_deref(),
        ) {
            (Some(a), Some(b)) if a.eq_ignore_ascii_case(b.trim()) => exact.push(ev),
            (Some(_), Some(_)) => {}
            _ => fuzzy.push(ev),
        }
    }

    if !exact.is_empty() { exact } else { fuzzy }
}

fn normalize_metric_key(s: &str) -> String {
    s.trim().to_ascii_lowercase().replace([' ', '-', '_'], "")
}

fn parse_scaled_number(raw: &str) -> Option<(f64, bool)> {
    let trimmed = raw.trim();
    let is_pct = trimmed.ends_with('%');
    let mut s = trimmed
        .trim_end_matches('%')
        .trim()
        .trim_start_matches("HK$")
        .trim_start_matches("US$")
        .trim_start_matches(['$', '€', '£', '¥'])
        .replace([',', ' '], "");
    if s.is_empty() {
        return None;
    }

    let mut scale = 1.0f64;
    if let Some(last) = s.chars().last() {
        match last {
            'B' | 'b' => {
                scale = 1e9;
                s.pop();
            }
            'M' | 'm' => {
                scale = 1e6;
                s.pop();
            }
            'K' | 'k' => {
                scale = 1e3;
                s.pop();
            }
            'T' | 't' => {
                scale = 1e12;
                s.pop();
            }
            _ => {}
        }
    }
    let val = s.parse::<f64>().ok()?;
    if !val.is_finite() {
        return None;
    }
    Some((val * scale, is_pct))
}

fn values_reconcile(claimed: &str, verified: &str) -> bool {
    if claimed.trim().eq_ignore_ascii_case(verified.trim()) {
        return true;
    }
    if let (Some((a, a_pct)), Some((b, b_pct))) =
        (parse_scaled_number(claimed), parse_scaled_number(verified))
    {
        let diff_ok = |x: f64, y: f64| -> bool {
            let denom = x.abs().max(y.abs()).max(1e-9);
            ((x - y).abs() / denom) <= 0.02
        };
        if diff_ok(a, b) {
            return true;
        }
        // 允许百分比形式 (74.0%) 与小数比率 (0.74) 等价对齐
        if a_pct != b_pct && (diff_ok(a / 100.0, b) || diff_ok(a, b / 100.0)) {
            return true;
        }
        return false;
    }
    let ca = claimed.trim().replace(',', "").to_ascii_lowercase();
    let vb = verified.trim().replace(',', "").to_ascii_lowercase();
    !ca.is_empty() && !vb.is_empty() && (ca == vb || vb.contains(&ca) || ca.contains(&vb))
}

fn evidence_dedup_key(ev: &EvidenceRef) -> String {
    format!(
        "{}|{}|{}|{}",
        ev.symbol.to_ascii_uppercase(),
        ev.metric.trim().to_ascii_lowercase(),
        ev.period
            .as_deref()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase(),
        ev.value_text.trim().to_ascii_lowercase()
    )
}
