//! 大模型请求的指数退避重试。
//!
//! 仅重试“瞬时”故障：429 限流、5xx 上游错误、连接重置/超时、流被截断等。
//! 认证失败、模型不存在、上下文超限等确定性错误会立即返回，避免无意义等待。
//! 重试判定优先使用 `rig` 自带的错误分类（`ProviderError::is_retryable`），
//! 并结合底层错误链/文本兜底识别兼容网关的瞬时连接故障，同时尊重 `Retry-After` 提示。

use std::error::Error as StdError;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rig::completion::PromptError;
use rig::error::ProviderError;
use tokio_util::sync::CancellationToken;

use crate::models::AgentError;

/// 指数退避策略：第 n 次失败后等待 `base_delay * 2^(n-1)`，并封顶 `max_delay`。
#[derive(Debug, Clone, Copy)]
pub(crate) struct RetryPolicy {
    /// 含首次请求在内的总尝试次数。
    pub(crate) max_attempts: u32,
    pub(crate) base_delay: Duration,
    pub(crate) max_delay: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_attempts: 4,
            base_delay: Duration::from_millis(500),
            max_delay: Duration::from_secs(20),
        }
    }
}

impl RetryPolicy {
    /// 不含抖动的指数退避延迟，便于测试与日志。
    pub(crate) fn exponential_backoff(&self, attempt: u32) -> Duration {
        let shift = attempt.saturating_sub(1).min(16);
        let delay = self
            .base_delay
            .checked_mul(1u32 << shift)
            .unwrap_or(self.max_delay);
        delay.min(self.max_delay)
    }

    /// 第 `attempt` 次失败后的等待时长。
    ///
    /// 供应商给出 `Retry-After` 时严格遵循（仍受 `max_delay` 封顶），
    /// 否则使用指数退避并叠加最多 20% 的抖动，避免并发请求同时重试。
    pub(crate) fn delay_for(&self, attempt: u32, retry_after: Option<Duration>) -> Duration {
        match retry_after {
            Some(hint) => hint.min(self.max_delay),
            None => {
                let base = self.exponential_backoff(attempt);
                (base + jitter(base)).min(self.max_delay)
            }
        }
    }

    /// 等待下一次重试；取消时立即返回 [`AgentError::Cancelled`]。
    pub(crate) async fn wait(
        &self,
        attempt: u32,
        retry_after: Option<Duration>,
        cancel: &CancellationToken,
    ) -> Result<(), AgentError> {
        if cancel.is_cancelled() {
            return Err(AgentError::Cancelled);
        }
        let delay = self.delay_for(attempt, retry_after);
        tokio::select! {
            _ = cancel.cancelled() => Err(AgentError::Cancelled),
            _ = tokio::time::sleep(delay) => Ok(()),
        }
    }
}

/// 一次失败的 LLM 请求是否值得重试。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RetryDecision {
    pub(crate) retryable: bool,
    /// 供应商要求的最短等待时间（`Retry-After`）。
    pub(crate) retry_after: Option<Duration>,
}

impl RetryDecision {
    /// 从 `rig` 的 `PromptError` 读取官方分类与 `Retry-After`，并结合错误链兜底识别瞬时故障。
    pub(crate) fn from_prompt_error(err: &PromptError) -> Self {
        match err {
            PromptError::Provider(provider_err) => {
                if matches!(provider_err, ProviderError::InvalidAuthentication(_)) {
                    return Self {
                        retryable: false,
                        retry_after: None,
                    };
                }
                let report = provider_err.report();
                let retry_after = report.retry_after(SystemTime::now());
                let retryable = if provider_err.is_retryable() {
                    true
                } else {
                    !is_non_retryable_status(
                        provider_err.provider_response_status().map(|s| s.as_u16()),
                    ) && is_transient_error_chain(provider_err)
                };
                Self {
                    retryable,
                    retry_after,
                }
            }
            PromptError::Report(report) => {
                let retry_after = report.retry_after(SystemTime::now());
                let retryable = if report.is_retryable() {
                    true
                } else {
                    !is_non_retryable_status(report.http_status) && is_transient_error_chain(report)
                };
                Self {
                    retryable,
                    retry_after,
                }
            }
            PromptError::MaxTurns { .. }
            | PromptError::Cancelled { .. }
            | PromptError::OutputSchemaMismatch { .. }
            | PromptError::UnknownToolCall { .. }
            | PromptError::Memory { .. } => Self {
                retryable: false,
                retry_after: None,
            },
            other => Self {
                retryable: is_transient_error_chain(other),
                retry_after: None,
            },
        }
    }
}

fn is_non_retryable_status(status: Option<u16>) -> bool {
    matches!(status, Some(400 | 401 | 403 | 404 | 413 | 422))
}

/// 沿 `Error::source()` 链与文本检查是否属于瞬时网络/限流/超时/截断故障。
pub(crate) fn is_transient_error_chain(err: &(dyn StdError + 'static)) -> bool {
    let mut current: Option<&(dyn StdError + 'static)> = Some(err);
    let mut depth = 0;
    while let Some(node) = current {
        if let Some(io_err) = node.downcast_ref::<std::io::Error>() {
            use std::io::ErrorKind;
            if matches!(
                io_err.kind(),
                ErrorKind::ConnectionReset
                    | ErrorKind::ConnectionAborted
                    | ErrorKind::BrokenPipe
                    | ErrorKind::UnexpectedEof
                    | ErrorKind::TimedOut
                    | ErrorKind::WouldBlock
                    | ErrorKind::Interrupted
            ) {
                return true;
            }
        }
        let msg = node.to_string();
        if is_deterministic_error_message(&msg) {
            return false;
        }
        if is_transient_error_message(&msg) {
            return true;
        }
        current = node.source();
        depth += 1;
        if depth >= 12 {
            break;
        }
    }
    false
}

pub(crate) fn is_deterministic_error_message(msg: &str) -> bool {
    let lower = msg.to_ascii_lowercase();
    lower.contains("invalid_api_key")
        || lower.contains("invalid authentication")
        || lower.contains("unauthorized")
        || lower.contains("401")
        || lower.contains("403")
        || lower.contains("forbidden")
        || lower.contains("model not found")
        || lower.contains("model_not_found")
        || lower.contains("does not exist")
        || lower.contains("context_length_exceeded")
        || lower.contains("maximum context length")
        || lower.contains("too many tokens")
}

pub(crate) fn is_transient_error_message(msg: &str) -> bool {
    let lower = msg.to_ascii_lowercase();
    lower.contains("429")
        || lower.contains("rate limit")
        || lower.contains("too many requests")
        || lower.contains("500")
        || lower.contains("502")
        || lower.contains("503")
        || lower.contains("504")
        || lower.contains("529")
        || lower.contains("bad gateway")
        || lower.contains("service unavailable")
        || lower.contains("gateway timeout")
        || lower.contains("overloaded")
        || lower.contains("connection reset")
        || lower.contains("connection closed")
        || lower.contains("broken pipe")
        || lower.contains("unexpected eof")
        || lower.contains("early eof")
        || lower.contains("timed out")
        || lower.contains("timeout")
        || lower.contains("stalled")
        || lower.contains("truncated")
        || lower.contains("try again")
}

/// 加性抖动：最多为 `delay` 的 20%，用当前时间纳秒做熵源，避免引入额外依赖。
fn jitter(delay: Duration) -> Duration {
    if delay.is_zero() {
        return Duration::ZERO;
    }
    let span_millis = (delay.as_millis() as u64 / 5).max(1);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos() as u64)
        .unwrap_or(0);
    Duration::from_millis(nanos % span_millis)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rig::http_client::StatusCode;

    fn policy(base_ms: u64, max_ms: u64) -> RetryPolicy {
        RetryPolicy {
            max_attempts: 5,
            base_delay: Duration::from_millis(base_ms),
            max_delay: Duration::from_millis(max_ms),
        }
    }

    #[test]
    fn backoff_grows_exponentially_and_is_capped() {
        let p = policy(100, 1_000);
        assert_eq!(p.exponential_backoff(1), Duration::from_millis(100));
        assert_eq!(p.exponential_backoff(2), Duration::from_millis(200));
        assert_eq!(p.exponential_backoff(3), Duration::from_millis(400));
        assert_eq!(p.exponential_backoff(4), Duration::from_millis(800));
        assert_eq!(p.exponential_backoff(5), Duration::from_millis(1_000));
        assert_eq!(p.exponential_backoff(99), Duration::from_millis(1_000));
    }

    #[test]
    fn retry_after_is_honored_and_capped() {
        let p = policy(100, 1_000);
        assert_eq!(
            p.delay_for(1, Some(Duration::from_millis(700))),
            Duration::from_millis(700)
        );
        assert_eq!(
            p.delay_for(1, Some(Duration::from_secs(60))),
            Duration::from_millis(1_000)
        );
    }

    #[test]
    fn exponential_delay_stays_within_jitter_bounds() {
        let p = policy(100, 1_000);
        for attempt in 1..=4 {
            let delay = p.delay_for(attempt, None);
            let base = p.exponential_backoff(attempt);
            assert!(delay >= base, "delay {delay:?} < base {base:?}");
            assert!(delay <= base + base / 5 + Duration::from_millis(1));
        }
        assert_eq!(p.delay_for(99, None), Duration::from_millis(1_000));
    }

    #[tokio::test]
    async fn wait_returns_immediately_when_cancelled() {
        let p = policy(60_000, 60_000);
        let cancel = CancellationToken::new();
        cancel.cancel();
        let started = std::time::Instant::now();
        let err = p
            .wait(1, Some(Duration::from_secs(60)), &cancel)
            .await
            .unwrap_err();
        assert!(matches!(err, AgentError::Cancelled));
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[tokio::test]
    async fn wait_completes_after_short_backoff() {
        let p = policy(5, 20);
        let cancel = CancellationToken::new();
        let res = p.wait(1, Some(Duration::from_millis(5)), &cancel).await;
        assert!(res.is_ok());
    }

    #[test]
    fn default_policy_retries_three_times() {
        let p = RetryPolicy::default();
        assert_eq!(p.max_attempts, 4);
        assert_eq!(p.exponential_backoff(1), Duration::from_millis(500));
        assert_eq!(
            p.delay_for(1, Some(Duration::from_secs(5))),
            Duration::from_secs(5)
        );
    }

    #[test]
    fn prompt_error_classification_covers_transient_and_deterministic_cases() {
        let truncated = PromptError::Provider(ProviderError::Truncated);
        assert!(RetryDecision::from_prompt_error(&truncated).retryable);

        let stalled = PromptError::Provider(ProviderError::Stalled(Duration::from_secs(15)));
        assert!(RetryDecision::from_prompt_error(&stalled).retryable);

        let rate_limited = PromptError::Provider(ProviderError::from_http_response(
            StatusCode::TOO_MANY_REQUESTS,
            "rate limit exceeded",
        ));
        assert!(RetryDecision::from_prompt_error(&rate_limited).retryable);

        let gateway_503 = PromptError::Provider(ProviderError::from_http_response(
            StatusCode::SERVICE_UNAVAILABLE,
            "upstream overloaded",
        ));
        assert!(RetryDecision::from_prompt_error(&gateway_503).retryable);

        let wrapped_reset = PromptError::Provider(ProviderError::Provider(
            "stream failed: connection reset by peer".to_string(),
        ));
        assert!(RetryDecision::from_prompt_error(&wrapped_reset).retryable);

        let auth_err = PromptError::Provider(ProviderError::from_http_response(
            StatusCode::UNAUTHORIZED,
            "invalid_api_key",
        ));
        assert!(!RetryDecision::from_prompt_error(&auth_err).retryable);

        let ctx_err = PromptError::Provider(ProviderError::from_http_response(
            StatusCode::BAD_REQUEST,
            "maximum context length exceeded",
        ));
        assert!(!RetryDecision::from_prompt_error(&ctx_err).retryable);

        let max_turns = PromptError::MaxTurns {
            max_turns: 16,
            chat_history: Vec::new(),
            prompt: rig::message::Message::user("hi"),
        };
        assert!(!RetryDecision::from_prompt_error(&max_turns).retryable);
    }
}
