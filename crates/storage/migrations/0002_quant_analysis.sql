-- Add index on artifacts(updated_at) for faster recent artifact listing.
-- Table CHECK constraint migration for `quant_analysis` is executed safely with
-- `PRAGMA foreign_keys = OFF` on a dedicated connection in StoragePool::run_migrations().
CREATE INDEX IF NOT EXISTS idx_artifacts_updated_at
    ON artifacts(updated_at DESC);
