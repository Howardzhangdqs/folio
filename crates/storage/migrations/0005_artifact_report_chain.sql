-- 为研究产物新增所属报告 ID 与对话线程 ID，用于将整条证据链聚合到单一报告下。
ALTER TABLE artifacts ADD COLUMN report_id TEXT REFERENCES artifacts(id) ON DELETE SET NULL;
ALTER TABLE artifacts ADD COLUMN thread_id TEXT;

CREATE INDEX IF NOT EXISTS idx_artifacts_report_id ON artifacts(report_id);
CREATE INDEX IF NOT EXISTS idx_artifacts_session_id ON artifacts(session_id);
CREATE INDEX IF NOT EXISTS idx_artifacts_thread_id ON artifacts(thread_id);
