use thiserror::Error;

/// 凭据存储与管理层的标准化错误。
#[derive(Debug, Error)]
pub enum CredentialError {
    #[error("invalid credential reference: {0}")]
    InvalidReference(String),

    #[error("OS credential store unavailable: {0}")]
    StoreUnavailable(String),

    #[error("credential not found for reference: {0}")]
    NotFound(String),

    #[error("credential store requires explicit user consent for memory-only mode: {0}")]
    ConsentRequired(String),

    #[error("keyring operation failed: {0}")]
    Backend(String),
}
