use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::sync::{Mutex, Semaphore};
use tokio_util::sync::CancellationToken;

use crate::fmp::error::DataError;

#[derive(Debug, Clone)]
struct CachedEntry {
    body: String,
    expires_at: Instant,
}

/// 应用全局共享单一 FMP 请求调度器：
/// - 控制最大并发数；
/// - 60 秒滑动窗口限流保护；
/// - 短期请求去重缓存（避免多面板和并发工具调用重复拉取同一端点）；
/// - 全程感知 `CancellationToken`。
#[derive(Debug)]
pub struct FmpRequestScheduler {
    concurrency_limit: Arc<Semaphore>,
    timestamps: Mutex<VecDeque<Instant>>,
    max_per_minute: Mutex<u32>,
    short_cache: Mutex<HashMap<String, CachedEntry>>,
    short_ttl: Duration,
}

impl FmpRequestScheduler {
    pub fn new(max_concurrent: usize, max_per_minute: u32, short_ttl: Duration) -> Self {
        Self {
            concurrency_limit: Arc::new(Semaphore::new(max_concurrent.max(1))),
            timestamps: Mutex::new(VecDeque::new()),
            max_per_minute: Mutex::new(max_per_minute.max(1)),
            short_cache: Mutex::new(HashMap::new()),
            short_ttl,
        }
    }

    pub async fn set_max_per_minute(&self, max_per_minute: u32) {
        let mut guard = self.max_per_minute.lock().await;
        *guard = max_per_minute.max(1);
    }

    pub async fn clear_cache(&self) {
        let mut guard = self.short_cache.lock().await;
        guard.clear();
    }

    /// 执行一次受限流、并发、缓存和取消保护的请求。
    pub async fn schedule<F, Fut>(
        &self,
        dedup_key: &str,
        cancel: &CancellationToken,
        op: F,
    ) -> Result<String, DataError>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<String, DataError>>,
    {
        if cancel.is_cancelled() {
            return Err(DataError::Cancelled);
        }

        // 1. 短期去重缓存命中检查
        {
            let mut cache = self.short_cache.lock().await;
            if let Some(entry) = cache.get(dedup_key) {
                if entry.expires_at > Instant::now() {
                    return Ok(entry.body.clone());
                }
                cache.remove(dedup_key);
            }
        }

        // 2. 等待并发信号量（可随时被取消）
        let _permit = tokio::select! {
            _ = cancel.cancelled() => return Err(DataError::Cancelled),
            res = self.concurrency_limit.acquire() => {
                res.map_err(|_| DataError::Cancelled)?
            }
        };

        // 3. 滑动窗口限流排队
        self.wait_for_rate_slot(cancel).await?;

        // 4. 执行实际请求（可随时被取消）
        let result = tokio::select! {
            _ = cancel.cancelled() => Err(DataError::Cancelled),
            res = op() => res,
        }?;

        // 5. 写入短期去重缓存
        if !self.short_ttl.is_zero() {
            let mut cache = self.short_cache.lock().await;
            if cache.len() > 256 {
                let now = Instant::now();
                cache.retain(|_, v| v.expires_at > now);
            }
            cache.insert(
                dedup_key.to_string(),
                CachedEntry {
                    body: result.clone(),
                    expires_at: Instant::now() + self.short_ttl,
                },
            );
        }

        Ok(result)
    }

    async fn wait_for_rate_slot(&self, cancel: &CancellationToken) -> Result<(), DataError> {
        loop {
            if cancel.is_cancelled() {
                return Err(DataError::Cancelled);
            }
            let max_rpm = *self.max_per_minute.lock().await;
            let wait_duration = {
                let mut q = self.timestamps.lock().await;
                let now = Instant::now();
                let window = Duration::from_secs(60);
                while let Some(&front) = q.front() {
                    if now.duration_since(front) >= window {
                        q.pop_front();
                    } else {
                        break;
                    }
                }
                if q.len() < max_rpm as usize {
                    q.push_back(now);
                    None
                } else {
                    q.front().map(|oldest| {
                        window
                            .saturating_sub(now.duration_since(*oldest))
                            .max(Duration::from_millis(25))
                    })
                }
            };

            match wait_duration {
                None => return Ok(()),
                Some(dur) => {
                    tokio::select! {
                        _ = cancel.cancelled() => return Err(DataError::Cancelled),
                        _ = tokio::time::sleep(dur) => {}
                    }
                }
            }
        }
    }
}
