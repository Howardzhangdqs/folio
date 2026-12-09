-- Add evidence verification & AI explanation persistence, plus fast-model insight cache.

CREATE TABLE IF NOT EXISTS evidence_explanations (
    evidence_id TEXT PRIMARY KEY,
    artifact_id TEXT NOT NULL,
    verification_status TEXT NOT NULL CHECK (
        verification_status IN (
            'verified_fact',
            'deterministic_calc',
            'model_inferred',
            'user_assumption',
            'needs_review'
        )
    ),
    verification_note TEXT,
    explanation_markdown TEXT NOT NULL,
    model_id TEXT NOT NULL,
    generated_at TEXT NOT NULL,
    FOREIGN KEY (evidence_id) REFERENCES evidence_refs(id) ON DELETE CASCADE,
    FOREIGN KEY (artifact_id) REFERENCES artifacts(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_evidence_explanations_artifact
    ON evidence_explanations(artifact_id);

CREATE TABLE IF NOT EXISTS fast_insights (
    cache_key TEXT PRIMARY KEY,
    task_kind TEXT NOT NULL,
    symbol TEXT,
    summary_text TEXT NOT NULL,
    sentiment TEXT,
    model_id TEXT NOT NULL,
    created_at TEXT NOT NULL,
    expires_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_fast_insights_kind_symbol
    ON fast_insights(task_kind, symbol);
