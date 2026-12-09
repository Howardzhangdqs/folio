-- Folio MVP SQLite Schema
-- 严格遵守 BYOK 安全红线：严禁在任何表保存明文 API Key，只允许保存 credential_ref。

CREATE TABLE IF NOT EXISTS provider_configs (
    id TEXT PRIMARY KEY,
    category TEXT NOT NULL CHECK (category IN ('llm', 'market_data')),
    provider_kind TEXT NOT NULL,
    display_name TEXT NOT NULL,
    base_url TEXT,
    default_model TEXT,
    credential_ref TEXT NOT NULL,
    capabilities_json TEXT,
    is_enabled INTEGER NOT NULL DEFAULT 1,
    is_default INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS watchlists (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS watchlist_items (
    watchlist_id TEXT NOT NULL,
    symbol TEXT NOT NULL,
    display_name TEXT,
    exchange TEXT,
    sort_order INTEGER NOT NULL DEFAULT 0,
    added_at TEXT NOT NULL,
    PRIMARY KEY (watchlist_id, symbol),
    FOREIGN KEY (watchlist_id) REFERENCES watchlists(id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS research_workspaces (
    id TEXT PRIMARY KEY,
    title TEXT NOT NULL,
    active_symbol TEXT,
    open_tabs_json TEXT NOT NULL DEFAULT '[]',
    layout_json TEXT NOT NULL DEFAULT '{}',
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS sessions (
    id TEXT PRIMARY KEY,
    workspace_id TEXT,
    title TEXT NOT NULL,
    symbol TEXT,
    skill_name TEXT,
    provider_id TEXT,
    status TEXT NOT NULL CHECK (status IN ('idle', 'running', 'completed', 'failed', 'cancelled', 'interrupted')),
    token_budget INTEGER NOT NULL DEFAULT 120000,
    tool_call_budget INTEGER NOT NULL DEFAULT 24,
    tokens_used INTEGER NOT NULL DEFAULT 0,
    tool_calls_used INTEGER NOT NULL DEFAULT 0,
    error_message TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS agent_events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    session_id TEXT NOT NULL,
    seq INTEGER NOT NULL,
    event_type TEXT NOT NULL,
    payload_json TEXT NOT NULL,
    created_at TEXT NOT NULL,
    FOREIGN KEY (session_id) REFERENCES sessions(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_agent_events_session_seq
    ON agent_events(session_id, seq);

CREATE TABLE IF NOT EXISTS artifacts (
    id TEXT PRIMARY KEY,
    session_id TEXT,
    symbol TEXT,
    kind TEXT NOT NULL CHECK (kind IN ('research_report', 'comparison_table', 'valuation_model', 'chart_spec', 'dataset_ref')),
    title TEXT NOT NULL,
    content_json TEXT NOT NULL,
    markdown_body TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    FOREIGN KEY (session_id) REFERENCES sessions(id) ON DELETE SET NULL
);

CREATE INDEX IF NOT EXISTS idx_artifacts_symbol
    ON artifacts(symbol);

CREATE TABLE IF NOT EXISTS evidence_refs (
    id TEXT PRIMARY KEY,
    artifact_id TEXT NOT NULL,
    symbol TEXT NOT NULL,
    metric TEXT NOT NULL,
    value_text TEXT NOT NULL,
    currency TEXT,
    period TEXT,
    fiscal_year INTEGER,
    formula TEXT,
    source TEXT NOT NULL,
    endpoint TEXT NOT NULL,
    retrieved_at TEXT NOT NULL,
    FOREIGN KEY (artifact_id) REFERENCES artifacts(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_evidence_refs_artifact
    ON evidence_refs(artifact_id);

CREATE TABLE IF NOT EXISTS tool_audit_logs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    session_id TEXT NOT NULL,
    tool_name TEXT NOT NULL,
    redacted_args_json TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('started', 'succeeded', 'failed', 'denied', 'cancelled')),
    duration_ms INTEGER,
    error_summary TEXT,
    created_at TEXT NOT NULL,
    FOREIGN KEY (session_id) REFERENCES sessions(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_tool_audit_session
    ON tool_audit_logs(session_id);

-- 短时本地行情与财报缓存，严格遵守 TTL 清理策略，禁止长期积攒规避订阅限制。
CREATE TABLE IF NOT EXISTS market_cache (
    cache_key TEXT PRIMARY KEY,
    endpoint TEXT NOT NULL,
    symbol TEXT,
    payload_json TEXT NOT NULL,
    retrieved_at TEXT NOT NULL,
    expires_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_market_cache_expires
    ON market_cache(expires_at);
