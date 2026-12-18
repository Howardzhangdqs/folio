use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use chrono::Utc;
use rust_decimal::prelude::ToPrimitive;
use serde_json::{Map, Number, Value, json};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use folio_finance::{
    Candle, CandleInterval, DataOriginKind, EvidenceRef, FinancialDataProvider,
    HistoricalPriceRequest, Quote, ScreenerFilter, StatementPeriod, StatementRequest, Symbol,
};
use folio_storage::{
    ArtifactDao, DEFAULT_WATCHLIST_ID, StoragePool, WatchlistDao, WorkspaceFileDao,
};

/// Rust 宿主向隔离 Python 沙箱暴露的数据访问桥接契约。
#[async_trait]
pub trait SandboxHostBridge: Send + Sync {
    async fn call_tool(
        &self,
        tool: &str,
        args: Value,
        evidence_out: &Mutex<Vec<EvidenceRef>>,
        cancel: CancellationToken,
    ) -> Result<Value, String>;
}

/// 连接真实金融数据源 (`FinancialDataProvider`) 与本地存储 (`StoragePool`) 的桥接实现。
/// 密钥与外部 HTTP 客户端完全隔离在宿主机此侧，绝不会进入 Wasm 内存或沙箱环境变量。
pub struct WorkspaceSandboxBridge {
    finance: Arc<dyn FinancialDataProvider>,
    storage: StoragePool,
}

impl WorkspaceSandboxBridge {
    pub fn new(finance: Arc<dyn FinancialDataProvider>, storage: StoragePool) -> Self {
        Self { finance, storage }
    }

    async fn handle_get_watchlist(&self) -> Result<Value, String> {
        let dao = WatchlistDao::new(&self.storage);
        dao.ensure_default_watchlist()
            .await
            .map_err(|e| format!("初始化自选列表失败: {e}"))?;
        let items = dao
            .list_items(DEFAULT_WATCHLIST_ID)
            .await
            .map_err(|e| format!("读取自选股列表失败: {e}"))?;

        let rows: Vec<Value> = items
            .into_iter()
            .map(|item| {
                json!({
                    "symbol": item.symbol,
                    "display_name": item.display_name,
                    "exchange": item.exchange,
                    "sort_order": item.sort_order,
                    "added_at": item.added_at,
                })
            })
            .collect();
        Ok(Value::Array(rows))
    }

    async fn handle_get_quote(
        &self,
        args: &Value,
        evidence_out: &Mutex<Vec<EvidenceRef>>,
        cancel: CancellationToken,
    ) -> Result<Value, String> {
        let raw_sym = args
            .get("symbol")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "缺少必需参数 symbol".to_string())?;
        let sym = validate_symbol(raw_sym)?;
        let quote = self
            .finance
            .quote(&sym, cancel)
            .await
            .map_err(|e| format!("获取 {} 实时报价失败: {e}", sym.as_str()))?;

        push_evidence(
            evidence_out,
            EvidenceRef {
                id: Uuid::new_v4().to_string(),
                symbol: quote.symbol.clone(),
                metric: "spot_price".to_string(),
                value_text: quote.price.to_string(),
                currency: Some(quote.currency.clone()),
                period: Some("SPOT".to_string()),
                fiscal_year: None,
                formula: None,
                source: quote.source.clone(),
                endpoint: quote.endpoint.clone(),
                origin_kind: DataOriginKind::LiveQuote,
                retrieved_at: Utc::now(),
            },
        );

        Ok(quote_to_json(&quote))
    }

    async fn handle_get_quotes(
        &self,
        args: &Value,
        evidence_out: &Mutex<Vec<EvidenceRef>>,
        cancel: CancellationToken,
    ) -> Result<Value, String> {
        let symbols = parse_symbol_list(args.get("symbols"), 20)?;
        let mut out = Map::new();
        for sym in symbols {
            match self.finance.quote(&sym, cancel.clone()).await {
                Ok(quote) => {
                    push_evidence(
                        evidence_out,
                        EvidenceRef {
                            id: Uuid::new_v4().to_string(),
                            symbol: quote.symbol.clone(),
                            metric: "spot_price".to_string(),
                            value_text: quote.price.to_string(),
                            currency: Some(quote.currency.clone()),
                            period: Some("SPOT".to_string()),
                            fiscal_year: None,
                            formula: None,
                            source: quote.source.clone(),
                            endpoint: quote.endpoint.clone(),
                            origin_kind: DataOriginKind::LiveQuote,
                            retrieved_at: Utc::now(),
                        },
                    );
                    out.insert(quote.symbol.clone(), quote_to_json(&quote));
                }
                Err(err) => {
                    out.insert(
                        sym.as_str().to_string(),
                        json!({ "error": err.to_string() }),
                    );
                }
            }
        }
        Ok(Value::Object(out))
    }

    async fn handle_get_candles(
        &self,
        args: &Value,
        evidence_out: &Mutex<Vec<EvidenceRef>>,
        cancel: CancellationToken,
    ) -> Result<Value, String> {
        let raw_sym = args
            .get("symbol")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "缺少必需参数 symbol".to_string())?;
        let sym = validate_symbol(raw_sym)?;
        let days = parse_candles_days(args);
        let interval = match args.get("interval").and_then(|v| v.as_str()) {
            Some("5min") => CandleInterval::FiveMin,
            _ => CandleInterval::Daily,
        };

        let candles = self
            .finance
            .historical_prices(
                HistoricalPriceRequest {
                    symbol: sym.clone(),
                    from: None,
                    to: None,
                    interval,
                    limit: Some(days),
                },
                cancel,
            )
            .await
            .map_err(|e| format!("获取 {} 历史 K 线失败: {e}", sym.as_str()))?;

        record_candles_evidence(&self.finance, &sym, &candles, evidence_out);
        Ok(Value::Array(candles.iter().map(candle_to_json).collect()))
    }

    async fn handle_get_candles_batch(
        &self,
        args: &Value,
        evidence_out: &Mutex<Vec<EvidenceRef>>,
        cancel: CancellationToken,
    ) -> Result<Value, String> {
        let symbols = parse_symbol_list(args.get("symbols"), 20)?;
        let days = parse_candles_days(args);
        let interval = match args.get("interval").and_then(|v| v.as_str()) {
            Some("5min") => CandleInterval::FiveMin,
            _ => CandleInterval::Daily,
        };

        let mut map = Map::new();
        for sym in symbols {
            match self
                .finance
                .historical_prices(
                    HistoricalPriceRequest {
                        symbol: sym.clone(),
                        from: None,
                        to: None,
                        interval,
                        limit: Some(days),
                    },
                    cancel.clone(),
                )
                .await
            {
                Ok(candles) => {
                    record_candles_evidence(&self.finance, &sym, &candles, evidence_out);
                    map.insert(
                        sym.as_str().to_string(),
                        Value::Array(candles.iter().map(candle_to_json).collect()),
                    );
                }
                Err(err) => {
                    map.insert(
                        sym.as_str().to_string(),
                        json!({ "error": err.to_string() }),
                    );
                }
            }
        }
        Ok(Value::Object(map))
    }

    async fn handle_get_financials(
        &self,
        args: &Value,
        evidence_out: &Mutex<Vec<EvidenceRef>>,
        cancel: CancellationToken,
    ) -> Result<Value, String> {
        let raw_sym = args
            .get("symbol")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "缺少必需参数 symbol".to_string())?;
        let sym = validate_symbol(raw_sym)?;
        let period = match args.get("period").and_then(|v| v.as_str()) {
            Some("quarter") => StatementPeriod::Quarter,
            _ => StatementPeriod::Annual,
        };
        let limit = args
            .get("limit")
            .and_then(|v| v.as_u64())
            .unwrap_or(5)
            .clamp(1, 12) as usize;

        let stmts = self
            .finance
            .financial_statements(
                StatementRequest {
                    symbol: sym.clone(),
                    period,
                    limit,
                },
                cancel,
            )
            .await
            .map_err(|e| format!("获取 {} 财务报表失败: {e}", sym.as_str()))?;

        if let Some(latest) = stmts.income_statements.first()
            && let Some(rev) = latest.revenue
        {
            push_evidence(
                evidence_out,
                EvidenceRef {
                    id: Uuid::new_v4().to_string(),
                    symbol: latest.symbol.clone(),
                    metric: "revenue".to_string(),
                    value_text: rev.to_string(),
                    currency: Some(latest.reported_currency.clone()),
                    period: Some(latest.period.clone()),
                    fiscal_year: latest.fiscal_year,
                    formula: None,
                    source: self.finance.capabilities().provider_name,
                    endpoint: "financial-statements".to_string(),
                    origin_kind: DataOriginKind::HistoricalFiling,
                    retrieved_at: Utc::now(),
                },
            );
        }

        let raw = serde_json::to_value(&stmts).map_err(|e| format!("序列化财务报表失败: {e}"))?;
        Ok(convert_numeric_strings_for_python(raw, None))
    }

    async fn handle_get_peers(
        &self,
        args: &Value,
        cancel: CancellationToken,
    ) -> Result<Value, String> {
        let raw_sym = args
            .get("symbol")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "缺少必需参数 symbol".to_string())?;
        let sym = validate_symbol(raw_sym)?;
        let profile = self
            .finance
            .company_profile(&sym, cancel.clone())
            .await
            .map_err(|e| format!("获取 {} 公司资料失败: {e}", sym.as_str()))?;

        let peers = self
            .finance
            .screen_stocks(
                ScreenerFilter {
                    sector: profile.sector.clone(),
                    exchange: None,
                    market_cap_more_than: None,
                    market_cap_lower_than: None,
                    beta_lower_than: None,
                    limit: Some(12),
                },
                cancel,
            )
            .await
            .unwrap_or_default();

        let mut rows = Vec::with_capacity(peers.len());
        for peer in peers {
            let mut item = convert_numeric_strings_for_python(
                serde_json::to_value(&peer).unwrap_or(Value::Null),
                None,
            );
            if let Some(obj) = item.as_object_mut() {
                obj.entry("sector".to_string())
                    .or_insert_with(|| Value::String(profile.sector.clone().unwrap_or_default()));
                obj.entry("industry".to_string())
                    .or_insert_with(|| Value::String(profile.industry.clone().unwrap_or_default()));
            }
            rows.push(item);
        }

        Ok(Value::Array(rows))
    }

    async fn handle_get_news(
        &self,
        args: &Value,
        cancel: CancellationToken,
    ) -> Result<Value, String> {
        let raw_sym = args
            .get("symbol")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "缺少必需参数 symbol".to_string())?;
        let sym = validate_symbol(raw_sym)?;
        let limit = args
            .get("limit")
            .and_then(|v| v.as_u64())
            .unwrap_or(10)
            .clamp(1, 30) as usize;
        let items = self
            .finance
            .stock_news(&sym, limit, cancel)
            .await
            .map_err(|e| format!("获取 {} 新闻失败: {e}", sym.as_str()))?;
        Ok(serde_json::to_value(&items).unwrap_or(Value::Array(Vec::new())))
    }

    async fn handle_read_artifact(&self, args: &Value) -> Result<Value, String> {
        let artifact_id = args
            .get("artifact_id")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.len() <= 128)
            .ok_or_else(|| "缺少或非法 artifact_id".to_string())?;

        let dao = ArtifactDao::new(&self.storage);
        let rec = dao
            .get(artifact_id)
            .await
            .map_err(|e| format!("查询工作区产物失败: {e}"))?
            .ok_or_else(|| format!("未找到工作区产物 {artifact_id}"))?;

        let parsed_content: Value = serde_json::from_str(&rec.content_json)
            .unwrap_or_else(|_| Value::String(rec.content_json.clone()));

        Ok(json!({
            "id": rec.id,
            "symbol": rec.symbol,
            "kind": rec.kind,
            "title": rec.title,
            "content": convert_numeric_strings_for_python(parsed_content, None),
            "markdown_body": rec.markdown_body,
            "created_at": rec.created_at,
            "updated_at": rec.updated_at,
        }))
    }

    async fn handle_list_workspace_files(&self) -> Result<Value, String> {
        let dao = WorkspaceFileDao::new(&self.storage);
        let items = dao
            .list(50)
            .await
            .map_err(|e| format!("查询已导入本地文件失败: {e}"))?;
        let rows: Vec<Value> = items
            .into_iter()
            .map(|f| {
                json!({
                    "id": f.id,
                    "name": f.name,
                    "extension": f.extension,
                    "mime_type": f.mime_type,
                    "size_bytes": f.size_bytes,
                    "line_count": f.line_count,
                    "schema_hint": f.schema_hint,
                    "summary": f.summary,
                    "updated_at": f.updated_at,
                })
            })
            .collect();
        Ok(Value::Array(rows))
    }

    async fn handle_read_workspace_file(
        &self,
        args: &Value,
        evidence_out: &Mutex<Vec<EvidenceRef>>,
    ) -> Result<Value, String> {
        const MAX_SANDBOX_FILE_BYTES: u64 = 16 * 1024 * 1024;
        let file_key = args
            .get("file_id")
            .or_else(|| args.get("id"))
            .or_else(|| args.get("name"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.len() <= 256)
            .ok_or_else(|| "缺少必需参数 file_id（可传文件 ID 或精确文件名）".to_string())?;

        let as_json = args
            .get("as_json")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        let dao = WorkspaceFileDao::new(&self.storage);
        let rec = dao
            .find_by_id_or_name(file_key)
            .await
            .map_err(|e| format!("查询导入文件失败: {e}"))?
            .ok_or_else(|| {
                format!(
                    "未找到工作区导入文件 `{file_key}`，请先调用 list_workspace_files() 确认可用文件"
                )
            })?;

        let meta = tokio::fs::metadata(&rec.stored_path)
            .await
            .map_err(|e| format!("无法访问已导入文件 `{}` 副本: {e}", rec.name))?;
        if meta.len() > MAX_SANDBOX_FILE_BYTES {
            return Err(format!(
                "文件 `{}` 体积为 {} 字节，超过沙箱直读上限 16 MiB",
                rec.name,
                meta.len()
            ));
        }

        let raw_text = tokio::fs::read_to_string(&rec.stored_path)
            .await
            .map_err(|e| format!("读取导入文件 `{}` 内容失败: {e}", rec.name))?;

        push_evidence(
            evidence_out,
            EvidenceRef {
                id: Uuid::new_v4().to_string(),
                symbol: "WORKSPACE".to_string(),
                metric: format!("workspace_file:{}", rec.name),
                value_text: format!("{} bytes / {} lines", rec.size_bytes, rec.line_count),
                currency: None,
                period: Some("IMPORTED".to_string()),
                fiscal_year: None,
                formula: None,
                source: format!("WorkspaceFile:{}", rec.name),
                endpoint: format!("sandbox:file:{}", rec.id),
                origin_kind: DataOriginKind::UserAssumption,
                retrieved_at: Utc::now(),
            },
        );

        let mut payload = json!({
            "id": rec.id,
            "name": rec.name,
            "extension": rec.extension,
            "mime_type": rec.mime_type,
            "size_bytes": rec.size_bytes,
            "line_count": rec.line_count,
            "schema_hint": rec.schema_hint,
            "summary": rec.summary,
        });

        if as_json {
            let parsed: Value = serde_json::from_str(&raw_text)
                .map_err(|e| format!("将文件 `{}` 解析为 JSON 失败: {e}", rec.name))?;
            if let Some(obj) = payload.as_object_mut() {
                obj.insert("json".to_string(), parsed);
            }
        } else if let Some(obj) = payload.as_object_mut() {
            obj.insert("content".to_string(), Value::String(raw_text));
        }

        Ok(payload)
    }
}

#[async_trait]
impl SandboxHostBridge for WorkspaceSandboxBridge {
    async fn call_tool(
        &self,
        tool: &str,
        args: Value,
        evidence_out: &Mutex<Vec<EvidenceRef>>,
        cancel: CancellationToken,
    ) -> Result<Value, String> {
        match tool {
            "get_watchlist" => self.handle_get_watchlist().await,
            "get_quote" => self.handle_get_quote(&args, evidence_out, cancel).await,
            "get_quotes" => self.handle_get_quotes(&args, evidence_out, cancel).await,
            "get_candles" => self.handle_get_candles(&args, evidence_out, cancel).await,
            "get_candles_batch" => {
                self.handle_get_candles_batch(&args, evidence_out, cancel)
                    .await
            }
            "get_financials" => {
                self.handle_get_financials(&args, evidence_out, cancel)
                    .await
            }
            "get_peers" => self.handle_get_peers(&args, cancel).await,
            "get_news" => self.handle_get_news(&args, cancel).await,
            "read_artifact" => self.handle_read_artifact(&args).await,
            "list_workspace_files" => self.handle_list_workspace_files().await,
            "read_workspace_file" => self.handle_read_workspace_file(&args, evidence_out).await,
            other => Err(format!("未知或未授权的宿主接口: {other}")),
        }
    }
}

pub fn validate_symbol(raw: &str) -> Result<Symbol, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 16 {
        return Err(format!("非法证券代码长度: {trimmed:?}"));
    }
    if !trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'^'))
    {
        return Err(format!(
            "非法证券代码 {trimmed:?}，仅允许字母、数字及 . - ^"
        ));
    }
    Ok(Symbol::new(trimmed))
}

fn parse_symbol_list(value: Option<&Value>, max_count: usize) -> Result<Vec<Symbol>, String> {
    let arr = value
        .and_then(|v| v.as_array())
        .ok_or_else(|| "缺少 symbols 数组参数".to_string())?;
    if arr.is_empty() {
        return Err("symbols 数组不能为空".to_string());
    }
    if arr.len() > max_count {
        return Err(format!("单次批量请求最多支持 {max_count} 个标的"));
    }
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let s = item
            .as_str()
            .ok_or_else(|| "symbols 数组元素必须为字符串".to_string())?;
        out.push(validate_symbol(s)?);
    }
    Ok(out)
}

fn parse_candles_days(args: &Value) -> usize {
    if let Some(days) = args
        .get("days")
        .or_else(|| args.get("limit"))
        .and_then(|v| v.as_u64())
    {
        return days.clamp(1, 2500) as usize;
    }
    match args
        .get("range")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .map(str::to_ascii_uppercase)
        .as_deref()
    {
        Some("1M") => 22,
        Some("3M") => 66,
        Some("6M") => 130,
        Some("1Y") => 252,
        Some("2Y") => 504,
        Some("3Y") => 756,
        Some("5Y") => 1260,
        _ => 252,
    }
}

fn quote_to_json(q: &Quote) -> Value {
    json!({
        "symbol": q.symbol,
        "name": q.name,
        "price": q.price.to_f64(),
        "change": q.change.and_then(|d| d.to_f64()),
        "change_percent": q.change_percent,
        "day_low": q.day_low.and_then(|d| d.to_f64()),
        "day_high": q.day_high.and_then(|d| d.to_f64()),
        "year_low": q.year_low.and_then(|d| d.to_f64()),
        "year_high": q.year_high.and_then(|d| d.to_f64()),
        "market_cap": q.market_cap.and_then(|d| d.to_f64()),
        "volume": q.volume,
        "avg_volume": q.avg_volume,
        "open": q.open.and_then(|d| d.to_f64()),
        "previous_close": q.previous_close.and_then(|d| d.to_f64()),
        "exchange": q.exchange,
        "currency": q.currency,
        "source": q.source,
    })
}

fn candle_to_json(c: &Candle) -> Value {
    json!({
        "date": c.date,
        "open": c.open.to_f64(),
        "high": c.high.to_f64(),
        "low": c.low.to_f64(),
        "close": c.close.to_f64(),
        "volume": c.volume,
        "change": c.change.and_then(|d| d.to_f64()),
        "change_percent": c.change_percent,
    })
}

fn record_candles_evidence(
    finance: &Arc<dyn FinancialDataProvider>,
    sym: &Symbol,
    candles: &[Candle],
    evidence_out: &Mutex<Vec<EvidenceRef>>,
) {
    if let Some(last) = candles.last() {
        let first_date = candles.first().map(|c| c.date.as_str()).unwrap_or("");
        push_evidence(
            evidence_out,
            EvidenceRef {
                id: Uuid::new_v4().to_string(),
                symbol: sym.as_str().to_string(),
                metric: "historical_ohlcv_close".to_string(),
                value_text: last
                    .close
                    .to_f64()
                    .map(|v| format!("{v:.2}"))
                    .unwrap_or_else(|| last.close.to_string()),
                currency: Some("USD".to_string()),
                period: Some(format!("{first_date}..{}", last.date)),
                fiscal_year: None,
                formula: None,
                source: finance.capabilities().provider_name,
                endpoint: "historical-price-eod/full".to_string(),
                origin_kind: DataOriginKind::HistoricalFiling,
                retrieved_at: Utc::now(),
            },
        );
    }
}

fn push_evidence(evidence_out: &Mutex<Vec<EvidenceRef>>, ev: EvidenceRef) {
    if let Ok(mut guard) = evidence_out.lock() {
        // 避免长批量循环产生过多重复证据导致 DB 冗余
        if guard.len() < 64 {
            guard.push(ev);
        }
    }
}

/// 将 `rust_decimal` 默认序列化生成的精确数字字符串转为原生 JSON 数值，
/// 便于 Python `numpy`/`pandas` 直接参与向量运算；保留文本/日期/代码等字段为字符串。
fn convert_numeric_strings_for_python(val: Value, key_hint: Option<&str>) -> Value {
    const TEXT_KEYS: &[&str] = &[
        "id",
        "symbol",
        "cik",
        "date",
        "filling_date",
        "accepted_date",
        "period",
        "reported_currency",
        "currency",
        "exchange",
        "title",
        "kind",
        "source",
        "endpoint",
        "url",
        "link",
        "final_link",
        "created_at",
        "updated_at",
    ];

    match val {
        Value::String(ref s) => {
            let is_text_field = key_hint.map(|k| TEXT_KEYS.contains(&k)).unwrap_or(false);
            if !is_text_field
                && looks_like_decimal_number(s)
                && let Ok(num) = s.parse::<f64>()
                && let Some(n) = Number::from_f64(num)
            {
                return Value::Number(n);
            }
            val
        }
        Value::Array(arr) => Value::Array(
            arr.into_iter()
                .map(|item| convert_numeric_strings_for_python(item, key_hint))
                .collect(),
        ),
        Value::Object(map) => {
            let mut out: BTreeMap<String, Value> = BTreeMap::new();
            for (k, v) in map {
                let converted = convert_numeric_strings_for_python(v, Some(&k));
                out.insert(k, converted);
            }
            Value::Object(out.into_iter().collect())
        }
        other => other,
    }
}

fn looks_like_decimal_number(s: &str) -> bool {
    let trimmed = s.trim();
    if trimmed.is_empty() || trimmed.len() > 24 {
        return false;
    }
    let unsigned = trimmed.strip_prefix('-').unwrap_or(trimmed);
    if unsigned.is_empty() {
        return false;
    }
    // 排除前导零编码（例如 "0001045810"）
    if unsigned.len() > 1 && unsigned.starts_with('0') && !unsigned.starts_with("0.") {
        return false;
    }
    let mut dot_seen = false;
    let mut has_digit = false;
    for b in unsigned.bytes() {
        if b.is_ascii_digit() {
            has_digit = true;
        } else if b == b'.' && !dot_seen {
            dot_seen = true;
        } else {
            return false;
        }
    }
    has_digit
}
