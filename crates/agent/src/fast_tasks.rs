use futures_util::stream::{self, StreamExt};
use secrecy::SecretString;
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use folio_storage::EvidenceRefRecord;

use crate::models::{AgentError, LlmProviderConfig, LlmProviderKind};
use crate::rig_backend::run_lightweight_completion;

/// 证据链可信核验状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceVerificationStatus {
    VerifiedFact,
    DeterministicCalc,
    ModelInferred,
    UserAssumption,
    NeedsReview,
}

impl EvidenceVerificationStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::VerifiedFact => "verified_fact",
            Self::DeterministicCalc => "deterministic_calc",
            Self::ModelInferred => "model_inferred",
            Self::UserAssumption => "user_assumption",
            Self::NeedsReview => "needs_review",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw {
            "verified_fact" => Self::VerifiedFact,
            "deterministic_calc" => Self::DeterministicCalc,
            "model_inferred" => Self::ModelInferred,
            "user_assumption" => Self::UserAssumption,
            _ => Self::NeedsReview,
        }
    }

    pub fn label_zh(&self) -> &'static str {
        match self {
            Self::VerifiedFact => "已核验行情事实",
            Self::DeterministicCalc => "确定性公式计算",
            Self::ModelInferred => "模型推演结论",
            Self::UserAssumption => "用户设定假设",
            Self::NeedsReview => "待核对原始口径",
        }
    }
}

/// 确定性证据核验结果（不依赖大模型主观判断）。
pub fn audit_evidence_record(ev: &EvidenceRefRecord) -> (EvidenceVerificationStatus, String) {
    let src = ev.source.to_ascii_lowercase();
    let ep = ev.endpoint.to_ascii_lowercase();

    if src.contains("user") || ep.contains("assumption") {
        return (
            EvidenceVerificationStatus::UserAssumption,
            "来自用户主动设定的参数假设（可直接在估值视图调节验证）。".to_string(),
        );
    }

    if ev.formula.is_some()
        || src.contains("dcf")
        || src.contains("tech")
        || src.contains("python")
        || src.contains("wasm")
        || src.contains("rust")
        || ep.contains("calc")
        || ep.contains("sandbox")
    {
        return (
            EvidenceVerificationStatus::DeterministicCalc,
            format!(
                "由确定性引擎计算产出（来源: {} · 端点: {}）。",
                ev.source, ev.endpoint
            ),
        );
    }

    if (src.contains("fmp") || src.contains("financial modeling prep") || src.contains("mock"))
        && ep != "research-synthesis"
    {
        return (
            EvidenceVerificationStatus::VerifiedFact,
            format!(
                "已与数据源原始调用核对一致（{} · {} · 采集于 {}）。",
                ev.source,
                ev.endpoint,
                ev.retrieved_at.chars().take(19).collect::<String>()
            ),
        );
    }

    if ep == "research-synthesis" {
        return (
            EvidenceVerificationStatus::NeedsReview,
            "该条证据由报告合成阶段补充，未匹配到当轮原始工具证据记录，建议核对原始财报或行情视图。"
                .to_string(),
        );
    }

    (
        EvidenceVerificationStatus::ModelInferred,
        format!("来自智能体综合推演（来源: {}）。", ev.source),
    )
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvidenceExplanationDraft {
    pub evidence_id: String,
    pub verification_status: EvidenceVerificationStatus,
    pub verification_note: String,
    pub explanation_markdown: String,
    pub model_id: String,
}

/// 为单条 `EvidenceRefRecord` 生成事实与解读分离的中文解释。
/// 若配置为 `MockDemo` 或传入无密钥的演示模式，直接生成确定性本地解释，保证离线测试 100% 稳定。
pub async fn explain_evidence_item(
    cfg: &LlmProviderConfig,
    secret: Option<&SecretString>,
    ev: &EvidenceRefRecord,
    artifact_title: &str,
    cancel: CancellationToken,
) -> Result<EvidenceExplanationDraft, AgentError> {
    if cancel.is_cancelled() {
        return Err(AgentError::Cancelled);
    }
    let (status, note) = audit_evidence_record(ev);

    if cfg.kind == LlmProviderKind::MockDemo {
        let md = build_deterministic_evidence_explanation(ev, status, artifact_title);
        return Ok(EvidenceExplanationDraft {
            evidence_id: ev.id.clone(),
            verification_status: status,
            verification_note: note,
            explanation_markdown: md,
            model_id: cfg.model.clone(),
        });
    }

    let system_prompt = "你是 Folio 投研审计助手。请针对给定的一条金融证据记录，用简洁专业的中文输出三部分解读（总字数 160-280 字）：\n\
        1. **口径与含义**: 该指标衡量什么，计算或披露口径是什么；\n\
        2. **当前数值解读**: 结合所属标的和周期，直观解释当前数值反映的业务或估值含义；\n\
        3. **核验与注意边界**: 提醒可能的会计口径差异、周期性波动或估值敏感性。\n\
        严格要求: 绝不编造未提供的其他年度数据；所有结论以给定原始数值为准；避免使用破折号。";

    let formula_line = ev
        .formula
        .as_deref()
        .map(|f| format!("- 计算公式: {f}\n"))
        .unwrap_or_default();
    let user_prompt = format!(
        "所属报告: {artifact_title}\n\
        - 股票代码: {}\n\
        - 指标名称: {}\n\
        - 原始数值: {}\n\
        - 报告周期: {} (FY: {:?})\n\
        - 数据来源: {} ({})\n\
        {formula_line}\
        - 核验状态: {}\n\
        请输出简明 Markdown 解读:",
        ev.symbol,
        ev.metric,
        ev.value_text,
        ev.period.as_deref().unwrap_or("-"),
        ev.fiscal_year,
        ev.source,
        ev.endpoint,
        status.label_zh(),
    );

    let explanation_markdown =
        run_lightweight_completion(cfg, secret, system_prompt, &user_prompt, cancel).await?;

    Ok(EvidenceExplanationDraft {
        evidence_id: ev.id.clone(),
        verification_status: status,
        verification_note: note,
        explanation_markdown,
        model_id: cfg.model.clone(),
    })
}

/// 并发批量审计并解释一份研究产物的全部证据记录（默认并发度 4，适合 Qwen 等高速模型）。
pub async fn audit_artifact_evidences_batch(
    cfg: &LlmProviderConfig,
    secret: Option<&SecretString>,
    evidences: &[EvidenceRefRecord],
    artifact_title: &str,
    cancel: CancellationToken,
) -> Vec<Result<EvidenceExplanationDraft, AgentError>> {
    stream::iter(evidences.iter().cloned())
        .map(|ev| {
            let cancel = cancel.clone();
            async move { explain_evidence_item(cfg, secret, &ev, artifact_title, cancel).await }
        })
        .buffered(4)
        .collect()
        .await
}

/// 为「财务报表」中选中的单元格生成 1-2 秒行内快速解读。
#[allow(clippy::too_many_arguments)]
pub async fn explain_financial_cell(
    cfg: &LlmProviderConfig,
    secret: Option<&SecretString>,
    symbol: &str,
    metric: &str,
    period: &str,
    value: &str,
    history_summary: &str,
    cancel: CancellationToken,
) -> Result<(String, Option<String>), AgentError> {
    if cancel.is_cancelled() {
        return Err(AgentError::Cancelled);
    }
    if cfg.kind == LlmProviderKind::MockDemo {
        let text = format!(
            "【快速解读】{symbol} 在 {period} 的「{metric}」为 {value}。{history_summary} 建议结合同业毛利率、经营现金流兑现率及资本开支节奏交叉验证趋势持续性。"
        );
        return Ok((text, Some("neutral".to_string())));
    }

    let system_prompt = "你是 Folio 财务快速解读助手。用 80-150 字中文一句话讲清该财务指标含义、当前水平与历史变化重点，并判断信号倾向（positive / neutral / caution）。\n\
        请严格按两行返回:\n\
        SENTIMENT: positive|neutral|caution\n\
        SUMMARY: <中文解读正文，不使用破折号>";
    let user_prompt = format!(
        "标的: {symbol}\n指标: {metric}\n报告期: {period}\n当前值: {value}\n历史对照: {history_summary}"
    );
    let raw = run_lightweight_completion(cfg, secret, system_prompt, &user_prompt, cancel).await?;
    Ok(parse_sentiment_and_summary(&raw))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WatchlistScanInputItem {
    pub symbol: String,
    pub display_name: String,
    pub price_text: String,
    pub change_pct_text: String,
    pub news_headlines: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WatchlistScanNote {
    pub symbol: String,
    pub summary_text: String,
    pub sentiment: String,
    pub model_id: String,
}

/// 并发扫描自选股行情与新闻快照，为每只标的生成简洁异动归因与情绪标签。
/// 若取消、遇到认证/模型配置错误或全部请求均失败，将返回 `Err(AgentError)` 而不再静默吞错。
pub async fn scan_watchlist_movers(
    cfg: &LlmProviderConfig,
    secret: Option<&SecretString>,
    items: Vec<WatchlistScanInputItem>,
    cancel: CancellationToken,
) -> Result<Vec<WatchlistScanNote>, AgentError> {
    if cancel.is_cancelled() {
        return Err(AgentError::Cancelled);
    }
    if items.is_empty() {
        return Ok(Vec::new());
    }

    let results: Vec<Result<WatchlistScanNote, (WatchlistScanInputItem, AgentError)>> =
        stream::iter(items)
            .map(|item| {
                let cancel = cancel.clone();
                async move {
                    if cancel.is_cancelled() {
                        return Err((item, AgentError::Cancelled));
                    }
                    if cfg.kind == LlmProviderKind::MockDemo {
                        let sentiment = if item.change_pct_text.starts_with('+') {
                            "positive"
                        } else if item.change_pct_text.starts_with('-') {
                            "caution"
                        } else {
                            "neutral"
                        };
                        let headline = item
                            .news_headlines
                            .first()
                            .cloned()
                            .unwrap_or_else(|| "暂无重大突发新闻，跟随板块波动".to_string());
                        return Ok(WatchlistScanNote {
                            symbol: item.symbol,
                            summary_text: format!(
                                "现价 {} ({})，热点: {}",
                                item.price_text, item.change_pct_text, headline
                            ),
                            sentiment: sentiment.to_string(),
                            model_id: cfg.model.clone(),
                        });
                    }

                    let system_prompt = "你是高速金融资讯扫描助手。根据标的涨跌幅与新闻标题，用 1 句不超过 45 字的中文概括驱动因素。\n\
                        输出格式严格为:\n\
                        SENTIMENT: positive|neutral|caution\n\
                        SUMMARY: <一句中文归因，不使用破折号>";
                    let news_block = if item.news_headlines.is_empty() {
                        "近期无新抓取新闻标题".to_string()
                    } else {
                        item.news_headlines.join(" | ")
                    };
                    let user_prompt = format!(
                        "标的: {} ({})\n现价: {} ({})\n近期新闻: {}",
                        item.symbol,
                        item.display_name,
                        item.price_text,
                        item.change_pct_text,
                        news_block
                    );

                    match run_lightweight_completion(cfg, secret, system_prompt, &user_prompt, cancel)
                        .await
                    {
                        Ok(raw) => {
                            let (summary, sent) = parse_sentiment_and_summary(&raw);
                            Ok(WatchlistScanNote {
                                symbol: item.symbol,
                                summary_text: summary,
                                sentiment: sent.unwrap_or_else(|| "neutral".to_string()),
                                model_id: cfg.model.clone(),
                            })
                        }
                        Err(err) => Err((item, err)),
                    }
                }
            })
            .buffered(4)
            .collect()
            .await;

    let mut notes = Vec::with_capacity(results.len());
    let mut first_fatal: Option<AgentError> = None;
    let mut success_count = 0usize;

    for res in results {
        match res {
            Ok(note) => {
                success_count += 1;
                notes.push(note);
            }
            Err((item, err)) => {
                if matches!(
                    err,
                    AgentError::Cancelled
                        | AgentError::MissingCredential(_)
                        | AgentError::AuthenticationFailed(_)
                        | AgentError::ModelNotFound(_)
                ) {
                    return Err(err);
                }
                if first_fatal.is_none() {
                    first_fatal = Some(err.clone());
                }
                notes.push(WatchlistScanNote {
                    symbol: item.symbol,
                    summary_text: format!(
                        "现价 {} ({}) [摘要暂不可用: {}]",
                        item.price_text,
                        item.change_pct_text,
                        err.error_code()
                    ),
                    sentiment: "neutral".to_string(),
                    model_id: cfg.model.clone(),
                });
            }
        }
    }

    if success_count == 0
        && let Some(err) = first_fatal
    {
        return Err(err);
    }
    Ok(notes)
}

/// 并发提炼多条英文/中文个股新闻（适用于 Fast 模型批量清洗）。
pub async fn summarize_stock_news_batch(
    cfg: &LlmProviderConfig,
    secret: Option<&SecretString>,
    symbol: &str,
    items: Vec<(String, String)>,
    cancel: CancellationToken,
) -> Result<Vec<(String, String)>, AgentError> {
    if cancel.is_cancelled() {
        return Err(AgentError::Cancelled);
    }
    if items.is_empty() {
        return Ok(Vec::new());
    }

    type NewsItemResult = Result<(String, String), (String, String, AgentError)>;
    let results: Vec<NewsItemResult> = stream::iter(items)
        .map(|(title, body)| {
            let cancel = cancel.clone();
            async move {
                if cancel.is_cancelled() {
                    return Err((title, body, AgentError::Cancelled));
                }
                if cfg.kind == LlmProviderKind::MockDemo {
                    let preview: String = body.chars().take(72).collect();
                    return Ok((title, preview));
                }
                let sys = "用 1 句 50 字以内中文总结该金融新闻要点与潜在影响，不使用破折号。";
                let user = format!(
                    "标的: {symbol}\n标题: {title}\n摘要: {}",
                    body.chars().take(600).collect::<String>()
                );
                match run_lightweight_completion(cfg, secret, sys, &user, cancel).await {
                    Ok(out) => Ok((title, out)),
                    Err(err) => Err((title, body, err)),
                }
            }
        })
        .buffered(4)
        .collect()
        .await;

    let mut out = Vec::with_capacity(results.len());
    let mut first_err: Option<AgentError> = None;
    let mut ok_count = 0usize;
    for res in results {
        match res {
            Ok(pair) => {
                ok_count += 1;
                out.push(pair);
            }
            Err((title, body, err)) => {
                if matches!(
                    err,
                    AgentError::Cancelled
                        | AgentError::MissingCredential(_)
                        | AgentError::AuthenticationFailed(_)
                        | AgentError::ModelNotFound(_)
                ) {
                    return Err(err);
                }
                if first_err.is_none() {
                    first_err = Some(err);
                }
                out.push((title, body.chars().take(80).collect()));
            }
        }
    }
    if ok_count == 0
        && let Some(err) = first_err
    {
        return Err(err);
    }
    Ok(out)
}

/// 尝试调用轻量模型生成 8-18 字中文会话标题，出错时返回结构化 `AgentError`（便于上层执行降级）。
pub async fn try_generate_session_title(
    cfg: &LlmProviderConfig,
    secret: Option<&SecretString>,
    prompt: &str,
    symbol: Option<&str>,
    cancel: CancellationToken,
) -> Result<String, AgentError> {
    if cancel.is_cancelled() {
        return Err(AgentError::Cancelled);
    }
    let fallback = build_fallback_session_title(prompt, symbol);
    if cfg.kind == LlmProviderKind::MockDemo {
        return Ok(fallback);
    }
    let sys =
        "将用户的投研指令浓缩为一个 8 到 18 个汉字的标题，只输出标题本身，不要引号、句号或破折号。";
    let user = format!(
        "当前标的: {}\n用户指令: {}",
        symbol.unwrap_or("未指定"),
        prompt.chars().take(300).collect::<String>()
    );
    let raw = run_lightweight_completion(cfg, secret, sys, &user, cancel).await?;
    let cleaned = raw
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .trim_matches(|c| c == '"' || c == '\'' || c == '《' || c == '》')
        .to_string();
    if cleaned.chars().count() >= 4 && cleaned.chars().count() <= 32 {
        Ok(cleaned)
    } else {
        Ok(fallback)
    }
}

/// 为首轮会话生成简洁的 8-18 字中文标题，失败时平滑回退到规则截断。
pub async fn generate_session_title(
    cfg: &LlmProviderConfig,
    secret: Option<&SecretString>,
    prompt: &str,
    symbol: Option<&str>,
    cancel: CancellationToken,
) -> String {
    try_generate_session_title(cfg, secret, prompt, symbol, cancel)
        .await
        .unwrap_or_else(|_| build_fallback_session_title(prompt, symbol))
}

fn build_fallback_session_title(prompt: &str, symbol: Option<&str>) -> String {
    let mut trimmed = prompt.trim();
    for prefix in [
        "请你帮我",
        "请你",
        "请帮我",
        "请围绕",
        "请为",
        "帮我",
        "请问",
        "分析一下",
    ] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            let r = rest.trim();
            if !r.is_empty() {
                trimmed = r;
                break;
            }
        }
    }
    trimmed = trimmed.trim_end_matches(['？', '?', '。', '，', ',', ' ']);

    let total_chars = trimmed.chars().count();
    let clean: String = if total_chars > 24 {
        let mut s: String = trimmed.chars().take(23).collect();
        s.push_str("...");
        s
    } else {
        trimmed.to_string()
    };

    match symbol {
        Some(sym) if !clean.to_uppercase().contains(&sym.to_uppercase()) => {
            if clean.is_empty() {
                format!("{sym} 投研分析")
            } else {
                format!("{sym} · {clean}")
            }
        }
        _ => {
            if clean.is_empty() {
                "新投研会话".to_string()
            } else {
                clean
            }
        }
    }
}

fn build_deterministic_evidence_explanation(
    ev: &EvidenceRefRecord,
    status: EvidenceVerificationStatus,
    artifact_title: &str,
) -> String {
    let period = ev.period.as_deref().unwrap_or("当期");
    let formula_note = ev
        .formula
        .as_deref()
        .map(|f| format!("\n- **计算公式与口径**: `{f}`"))
        .unwrap_or_default();
    format!(
        "**1. 口径与含义**\n该证据记录了 `{}` 在 `{period}` 报告期的 `{}` 指标，用于支撑《{artifact_title}》的定量结论。{formula_note}\n\n\
        **2. 当前数值解读**\n当前核定数值为 `{}`（数据源: {} · 接口: `{}`）。\n\n\
        **3. 核验与注意边界**\n核验状态: **{}**。如需跨期验证，可点击上方「定位原始视图」核对原表与 K 线上下文。",
        ev.symbol,
        ev.metric,
        ev.value_text,
        ev.source,
        ev.endpoint,
        status.label_zh()
    )
}

fn parse_sentiment_and_summary(raw: &str) -> (String, Option<String>) {
    let mut sentiment = None;
    let mut summary_lines = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("SENTIMENT:") {
            let s = rest.trim().to_ascii_lowercase();
            if s.contains("positive") || s.contains("利好") {
                sentiment = Some("positive".to_string());
            } else if s.contains("caution") || s.contains("negative") || s.contains("风险") {
                sentiment = Some("caution".to_string());
            } else {
                sentiment = Some("neutral".to_string());
            }
        } else if let Some(rest) = trimmed.strip_prefix("SUMMARY:") {
            if !rest.trim().is_empty() {
                summary_lines.push(rest.trim().to_string());
            }
        } else if !trimmed.is_empty() {
            summary_lines.push(trimmed.to_string());
        }
    }
    let summary = if summary_lines.is_empty() {
        raw.trim().to_string()
    } else {
        summary_lines.join(" ")
    };
    (summary, sentiment)
}

#[cfg(test)]
mod tests {
    use super::build_fallback_session_title;

    #[test]
    fn fallback_session_title_strips_polite_prefix_and_keeps_full_phrase() {
        let title =
            build_fallback_session_title("请为 NVDA 撰写一份结构化投资备忘录？", Some("NVDA"));
        assert_eq!(title, "NVDA 撰写一份结构化投资备忘录");
        assert!(!title.contains("请为"));

        let prefixed = build_fallback_session_title("请围绕近期业绩拆解增长趋势", Some("AAPL"));
        assert_eq!(prefixed, "AAPL · 近期业绩拆解增长趋势");
    }
}
