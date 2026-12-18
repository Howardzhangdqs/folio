-- 本地导入研究资料文件注册表（支持用户拖拽/选择后供 Agent 与 Python 沙箱安全按需读取）
CREATE TABLE IF NOT EXISTS workspace_files (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    stored_path TEXT NOT NULL,
    source_path TEXT,
    mime_type TEXT NOT NULL,
    extension TEXT NOT NULL,
    size_bytes INTEGER NOT NULL,
    line_count INTEGER NOT NULL,
    sha256 TEXT NOT NULL,
    schema_hint TEXT,
    summary TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_workspace_files_updated_at ON workspace_files(updated_at DESC);
CREATE INDEX IF NOT EXISTS idx_workspace_files_sha256 ON workspace_files(sha256);
