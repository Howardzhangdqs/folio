use thiserror::Error;

/// FMP 与金融数据引擎的 8 类标准化错误分类（对应研发计划 5.3.3 节）。
#[derive(Debug, Clone, Error)]
pub enum DataError {
    #[error("invalid API key: {0}")]
    InvalidApiKey(String),

    #[error("unauthorized endpoint for current subscription tier: {endpoint}")]
    UnauthorizedEndpoint { endpoint: String, detail: String },

    #[error("rate limited (429): {detail}")]
    RateLimited {
        retry_after_secs: Option<u64>,
        detail: String,
    },

    #[error("network timeout on {endpoint}: {detail}")]
    NetworkTimeout { endpoint: String, detail: String },

    #[error("upstream server error ({status}): {detail}")]
    ServerError { status: u16, detail: String },

    #[error("empty response for {endpoint} ({symbol})")]
    EmptyResponse { endpoint: String, symbol: String },

    #[error("invalid response payload from {endpoint}: {detail}")]
    InvalidResponse { endpoint: String, detail: String },

    #[error("request cancelled")]
    Cancelled,
}

impl DataError {
    /// 是否属于可通过有限指数退避重试恢复的瞬态错误。
    pub fn is_retryable(&self) -> bool {
        matches!(self, Self::NetworkTimeout { .. } | Self::ServerError { .. })
    }

    /// 是否需要中止请求并提示用户更换 API Key 或升级订阅。
    pub fn requires_user_action(&self) -> bool {
        matches!(
            self,
            Self::InvalidApiKey(_) | Self::UnauthorizedEndpoint { .. }
        )
    }
}
