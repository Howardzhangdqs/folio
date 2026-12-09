use std::sync::Arc;

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;

use folio_finance::{DataOriginKind, EvidenceRef, Symbol};
use folio_storage::{ArtifactDao, ArtifactKind, DEFAULT_WATCHLIST_ID, WatchlistDao};

use crate::models::{ToolOutput, WorkspaceCommand};
use crate::tools::{ToolRuntimeEnv, make_evidence};

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreateChartInput {
    pub symbol: String,
    pub indicators: Option<Vec<String>>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct EvidenceItemInput {
    pub metric: String,
    pub value: String,
    pub currency: Option<String>,
    pub period: Option<String>,
    pub fiscal_year: Option<i32>,
    pub formula: Option<String>,
    pub source: Option<String>,
    pub endpoint: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreateResearchReportInput {
    pub symbol: String,
    pub title: String,
    pub markdown_body: String,
    pub evidence: Option<Vec<EvidenceItemInput>>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UpdateWatchlistInput {
    pub action: String,
    pub symbol: String,
    pub display_name: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetWatchlistInput {}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListArtifactsInput {
    pub symbol: Option<String>,
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ReadArtifactInput {
    pub artifact_id: String,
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

    let mut evidence_refs: Vec<EvidenceRef> = Vec::new();
    let mut seen_keys = std::collections::HashSet::<String>::new();

    for item in input.evidence.unwrap_or_default() {
        let matched = find_matching_session_evidence(
            &session_pool,
            sym.as_str(),
            &item.metric,
            &item.value,
            item.period.as_deref(),
        );
        let ev = if let Some(real_ev) = matched {
            EvidenceRef {
                id: uuid::Uuid::new_v4().to_string(),
                symbol: real_ev.symbol.clone(),
                metric: real_ev.metric.clone(),
                value_text: real_ev.value_text.clone(),
                currency: item.currency.or_else(|| real_ev.currency.clone()),
                period: item.period.or_else(|| real_ev.period.clone()),
                fiscal_year: item.fiscal_year.or(real_ev.fiscal_year),
                formula: item.formula.or_else(|| real_ev.formula.clone()),
                source: real_ev.source.clone(),
                endpoint: real_ev.endpoint.clone(),
                origin_kind: real_ev.origin_kind.clone(),
                retrieved_at: real_ev.retrieved_at,
            }
        } else {
            let inferred_origin = if item.source.as_deref().is_some_and(|s| s.contains("User"))
                || item
                    .endpoint
                    .as_deref()
                    .is_some_and(|e| e.contains("assumption"))
            {
                DataOriginKind::UserAssumption
            } else {
                DataOriginKind::ModelEstimate
            };
            make_evidence(
                sym.as_str(),
                &item.metric,
                item.value,
                item.currency,
                item.period,
                item.fiscal_year,
                item.formula,
                item.source.as_deref().unwrap_or("Agent Synthesis"),
                item.endpoint.as_deref().unwrap_or("research-synthesis"),
                inferred_origin,
            )
        };
        let key = evidence_dedup_key(&ev);
        if seen_keys.insert(key) {
            evidence_refs.push(ev);
        }
    }

    // 自动补录本次会话中针对同一标的已验证的底层数据与计算证据（上限补足至 12 条，去重）
    for real_ev in session_pool
        .iter()
        .filter(|e| e.symbol.eq_ignore_ascii_case(sym.as_str()))
    {
        if evidence_refs.len() >= 12 {
            break;
        }
        let key = evidence_dedup_key(real_ev);
        if seen_keys.insert(key) {
            let mut cloned = real_ev.clone();
            cloned.id = uuid::Uuid::new_v4().to_string();
            evidence_refs.push(cloned);
        }
    }

    let artifact_id = env
        .persist_artifact(
            Some(sym.as_str()),
            ArtifactKind::ResearchReport,
            &input.title,
            json!({
                "symbol": sym.as_str(),
                "title": input.title,
                "evidence_count": evidence_refs.len(),
            }),
            Some(input.markdown_body),
            &evidence_refs,
        )
        .await?;

    let _ = env.workspace_tx.send(WorkspaceCommand::OpenArtifact {
        artifact_id: artifact_id.clone(),
        title: input.title.clone(),
    });

    Ok(ToolOutput {
        summary: format!(
            "Saved research report `{}` (id: `{artifact_id}`) with {} traceable evidence citations",
            input.title,
            evidence_refs.len()
        ),
        artifact_ids: vec![artifact_id],
        evidence: evidence_refs,
        structured_data: json!({
            "symbol": sym.as_str(),
            "title": input.title,
        }),
    })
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

    let action_lower = input.action.trim().to_lowercase();
    let msg = match action_lower.as_str() {
        "remove" | "delete" => {
            let removed = dao
                .remove_symbol(DEFAULT_WATCHLIST_ID, sym.as_str())
                .await
                .map_err(|e| e.to_string())?;
            if removed {
                format!("Removed {} from watchlist", sym.as_str())
            } else {
                format!("{} was not in watchlist", sym.as_str())
            }
        }
        _ => {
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
            format!("Added {} to watchlist", sym.as_str())
        }
    };

    let _ = env.workspace_tx.send(WorkspaceCommand::RefreshWatchlist);

    Ok(ToolOutput {
        summary: msg,
        artifact_ids: Vec::new(),
        evidence: Vec::new(),
        structured_data: json!({
            "action": action_lower,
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

fn find_matching_session_evidence<'a>(
    pool: &'a [EvidenceRef],
    symbol: &str,
    metric: &str,
    value: &str,
    period: Option<&str>,
) -> Option<&'a EvidenceRef> {
    let norm_metric = metric.trim().to_ascii_lowercase();
    let norm_val = value.trim().replace(',', "").to_ascii_lowercase();
    pool.iter().rev().find(|ev| {
        if !ev.symbol.eq_ignore_ascii_case(symbol) {
            return false;
        }
        let ev_metric = ev.metric.trim().to_ascii_lowercase();
        let metric_match = ev_metric == norm_metric
            || ev_metric.contains(&norm_metric)
            || norm_metric.contains(&ev_metric);
        let period_match = match (period, ev.period.as_deref()) {
            (Some(a), Some(b)) => a.trim().eq_ignore_ascii_case(b.trim()),
            _ => true,
        };
        let ev_val = ev.value_text.trim().replace(',', "").to_ascii_lowercase();
        let value_match =
            ev_val == norm_val || ev_val.contains(&norm_val) || norm_val.contains(&ev_val);
        metric_match && (period_match || value_match)
    })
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
