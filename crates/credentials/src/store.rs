use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, RwLock};

use keyring::Entry;
use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};

use crate::error::CredentialError;

/// Keyring 服务命名空间，所有系统凭据统一写入该 service。
pub const KEYRING_SERVICE: &str = "folio";

/// 凭据存储后端模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CredentialBackendMode {
    /// 使用操作系统安全凭据库（macOS Keychain / Windows Credential Manager / Linux Secret Service）。
    OsKeyring,
    /// Linux 无 Secret Service 等受限环境下，经用户显式授权仅保留在当前进程内存中。
    MemorySessionOnly,
}

/// 标准化凭据引用键（不包含任何明文密钥）。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CredentialRef(String);

impl CredentialRef {
    /// 构造 FMP 默认数据源凭据引用。
    pub fn fmp_default() -> Self {
        Self("folio/fmp/default".to_string())
    }

    /// 构造指定 LLM Provider 的凭据引用。
    pub fn llm_provider(provider_id: &str) -> Result<Self, CredentialError> {
        let trimmed = provider_id.trim();
        if trimmed.is_empty()
            || trimmed.contains(char::is_whitespace)
            || trimmed.contains("..")
            || trimmed.contains(':')
        {
            return Err(CredentialError::InvalidReference(provider_id.to_string()));
        }
        Ok(Self(format!("folio/llm/{trimmed}")))
    }

    /// 从持久化引用字符串解析并校验格式。
    pub fn parse(raw: &str) -> Result<Self, CredentialError> {
        let trimmed = raw.trim();
        if !trimmed.starts_with("folio/") || trimmed.len() <= "folio/".len() {
            return Err(CredentialError::InvalidReference(raw.to_string()));
        }
        if trimmed.contains(char::is_whitespace) {
            return Err(CredentialError::InvalidReference(raw.to_string()));
        }
        Ok(Self(trimmed.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for CredentialRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// 内存保护密钥包装器，Debug/Display 永远输出 `[REDACTED]`，防止意外打印泄露。
#[derive(Clone)]
pub struct ProtectedSecret(SecretString);

impl ProtectedSecret {
    pub fn new(value: impl Into<Box<str>>) -> Self {
        Self(SecretString::new(value.into()))
    }

    pub fn from_secret_string(secret: SecretString) -> Self {
        Self(secret)
    }

    pub fn inner(&self) -> &SecretString {
        &self.0
    }

    pub fn into_inner(self) -> SecretString {
        self.0
    }

    /// 生成可安全用于 UI 设置页显示的掩码预览，例如 `sk-••••1234`。
    pub fn masked_preview(&self) -> String {
        mask_secret_str(self.0.expose_secret())
    }
}

impl fmt::Debug for ProtectedSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

impl fmt::Display for ProtectedSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

/// 生成不泄露完整明文的掩码字符串。
pub fn mask_secret_str(raw: &str) -> String {
    let trimmed = raw.trim();
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.is_empty() {
        return String::new();
    }
    if chars.len() <= 4 {
        return "••••".to_string();
    }
    if chars.len() <= 8 {
        let suffix: String = chars[chars.len() - 2..].iter().collect();
        return format!("••••{suffix}");
    }
    let prefix: String = chars[..3].iter().collect();
    let suffix: String = chars[chars.len() - 4..].iter().collect();
    format!("{prefix}••••{suffix}")
}

/// 统一凭据读写抽象。
pub trait CredentialStore: Send + Sync {
    fn mode(&self) -> CredentialBackendMode;
    fn set_secret(&self, key: &CredentialRef, secret: &SecretString)
    -> Result<(), CredentialError>;
    fn get_secret(&self, key: &CredentialRef) -> Result<Option<SecretString>, CredentialError>;
    fn delete_secret(&self, key: &CredentialRef) -> Result<(), CredentialError>;

    fn has_secret(&self, key: &CredentialRef) -> Result<bool, CredentialError> {
        Ok(self.get_secret(key)?.is_some())
    }
}

/// 操作系统原生凭据库后端（Keychain / Credential Manager / Secret Service）。
#[derive(Debug, Default)]
pub struct OsKeyringStore;

impl OsKeyringStore {
    pub fn new() -> Self {
        Self
    }

    /// 探测操作系统凭据库是否可用。
    pub fn probe_status() -> Result<(), CredentialError> {
        match Entry::store_status() {
            Ok(()) => Ok(()),
            Err(err) => Err(CredentialError::StoreUnavailable(err.to_string())),
        }
    }
}

impl CredentialStore for OsKeyringStore {
    fn mode(&self) -> CredentialBackendMode {
        CredentialBackendMode::OsKeyring
    }

    fn set_secret(
        &self,
        key: &CredentialRef,
        secret: &SecretString,
    ) -> Result<(), CredentialError> {
        let entry = Entry::new(KEYRING_SERVICE, key.as_str())
            .map_err(|e| CredentialError::StoreUnavailable(e.to_string()))?;
        entry
            .set_password(secret.expose_secret())
            .map_err(|e| CredentialError::Backend(e.to_string()))
    }

    fn get_secret(&self, key: &CredentialRef) -> Result<Option<SecretString>, CredentialError> {
        let entry = Entry::new(KEYRING_SERVICE, key.as_str())
            .map_err(|e| CredentialError::StoreUnavailable(e.to_string()))?;
        match entry.get_password() {
            Ok(val) => Ok(Some(SecretString::new(val.into_boxed_str()))),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(keyring::Error::NoDefaultStore) => Err(CredentialError::StoreUnavailable(
                "no default credential store".into(),
            )),
            Err(err) => Err(CredentialError::Backend(err.to_string())),
        }
    }

    fn delete_secret(&self, key: &CredentialRef) -> Result<(), CredentialError> {
        let entry = Entry::new(KEYRING_SERVICE, key.as_str())
            .map_err(|e| CredentialError::StoreUnavailable(e.to_string()))?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(err) => Err(CredentialError::Backend(err.to_string())),
        }
    }
}

/// 仅当前进程内存保留凭据的后端（绝不落盘）。
#[derive(Default)]
pub struct MemorySessionStore {
    entries: Arc<RwLock<HashMap<String, SecretString>>>,
}

impl fmt::Debug for MemorySessionStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let count = self.entries.read().map(|guard| guard.len()).unwrap_or(0);
        f.debug_struct("MemorySessionStore")
            .field("mode", &CredentialBackendMode::MemorySessionOnly)
            .field("entry_count", &count)
            .finish()
    }
}

impl MemorySessionStore {
    pub fn new() -> Self {
        Self::default()
    }
}

impl CredentialStore for MemorySessionStore {
    fn mode(&self) -> CredentialBackendMode {
        CredentialBackendMode::MemorySessionOnly
    }

    fn set_secret(
        &self,
        key: &CredentialRef,
        secret: &SecretString,
    ) -> Result<(), CredentialError> {
        let mut guard = self
            .entries
            .write()
            .map_err(|_| CredentialError::Backend("memory store lock poisoned".into()))?;
        guard.insert(
            key.as_str().to_string(),
            SecretString::new(secret.expose_secret().to_owned().into_boxed_str()),
        );
        Ok(())
    }

    fn get_secret(&self, key: &CredentialRef) -> Result<Option<SecretString>, CredentialError> {
        let guard = self
            .entries
            .read()
            .map_err(|_| CredentialError::Backend("memory store lock poisoned".into()))?;
        Ok(guard
            .get(key.as_str())
            .map(|s| SecretString::new(s.expose_secret().to_owned().into_boxed_str())))
    }

    fn delete_secret(&self, key: &CredentialRef) -> Result<(), CredentialError> {
        let mut guard = self
            .entries
            .write()
            .map_err(|_| CredentialError::Backend("memory store lock poisoned".into()))?;
        guard.remove(key.as_str());
        Ok(())
    }
}

/// 凭据管理器状态快照，用于 UI 与隐私页展示。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CredentialStatus {
    pub active_mode: Option<CredentialBackendMode>,
    pub os_keyring_available: bool,
    pub os_keyring_error: Option<String>,
}

/// 应用层统一凭据管理器：
/// - 优先使用系统凭据库（`OsKeyringStore`）。
/// - 当系统凭据库不可用（例如无 Secret Service 的 Linux 桌面）时，绝不静默退回明文文件，
///   必须由调用方（经用户明确确认后）调用 `enable_memory_session_mode()` 显式激活内存模式。
pub struct CredentialManager {
    inner: RwLock<ManagerState>,
}

struct ManagerState {
    store: Option<Arc<dyn CredentialStore>>,
    os_keyring_available: bool,
    os_keyring_error: Option<String>,
}

impl fmt::Debug for CredentialManager {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let status = self.status();
        f.debug_struct("CredentialManager")
            .field("status", &status)
            .finish()
    }
}

impl CredentialManager {
    /// 初始化管理器并探测操作系统凭据库可用性。
    pub fn initialize() -> Self {
        match OsKeyringStore::probe_status() {
            Ok(()) => {
                tracing::info!(mode = "os_keyring", "OS credential store initialized");
                Self {
                    inner: RwLock::new(ManagerState {
                        store: Some(Arc::new(OsKeyringStore::new())),
                        os_keyring_available: true,
                        os_keyring_error: None,
                    }),
                }
            }
            Err(err) => {
                tracing::warn!(
                    error = %err,
                    "OS credential store unavailable; waiting for explicit user consent before enabling memory-only session mode"
                );
                Self {
                    inner: RwLock::new(ManagerState {
                        store: None,
                        os_keyring_available: false,
                        os_keyring_error: Some(err.to_string()),
                    }),
                }
            }
        }
    }

    /// 创建纯内存会话模式管理器（主要用于测试或用户明确选择内存保留）。
    pub fn memory_only() -> Self {
        Self {
            inner: RwLock::new(ManagerState {
                store: Some(Arc::new(MemorySessionStore::new())),
                os_keyring_available: false,
                os_keyring_error: Some("explicitly configured as memory-only".to_string()),
            }),
        }
    }

    /// 用户明确确认后，切换到仅当前进程内存保留凭据的模式（禁止静默明文落盘）。
    pub fn enable_memory_session_mode(&self) -> Result<(), CredentialError> {
        let mut guard = self
            .inner
            .write()
            .map_err(|_| CredentialError::Backend("credential manager lock poisoned".into()))?;
        guard.store = Some(Arc::new(MemorySessionStore::new()));
        tracing::info!(
            mode = "memory_session_only",
            "Memory-only credential mode enabled by user"
        );
        Ok(())
    }

    /// 重新探测并恢复使用 OS Keyring（例如用户启动了 Secret Service 后）。
    pub fn retry_os_keyring(&self) -> Result<(), CredentialError> {
        OsKeyringStore::probe_status()?;
        let mut guard = self
            .inner
            .write()
            .map_err(|_| CredentialError::Backend("credential manager lock poisoned".into()))?;
        guard.os_keyring_available = true;
        guard.os_keyring_error = None;
        guard.store = Some(Arc::new(OsKeyringStore::new()));
        Ok(())
    }

    pub fn status(&self) -> CredentialStatus {
        match self.inner.read() {
            Ok(guard) => CredentialStatus {
                active_mode: guard.store.as_ref().map(|s| s.mode()),
                os_keyring_available: guard.os_keyring_available,
                os_keyring_error: guard.os_keyring_error.clone(),
            },
            Err(_) => CredentialStatus {
                active_mode: None,
                os_keyring_available: false,
                os_keyring_error: Some("credential manager lock poisoned".to_string()),
            },
        }
    }

    fn active_store(&self) -> Result<Arc<dyn CredentialStore>, CredentialError> {
        let guard = self
            .inner
            .read()
            .map_err(|_| CredentialError::Backend("credential manager lock poisoned".into()))?;
        match (&guard.store, &guard.os_keyring_error) {
            (Some(store), _) => Ok(Arc::clone(store)),
            (None, Some(reason)) => Err(CredentialError::ConsentRequired(reason.clone())),
            (None, None) => Err(CredentialError::StoreUnavailable(
                "no credential backend initialized".to_string(),
            )),
        }
    }

    pub fn set_secret(
        &self,
        key: &CredentialRef,
        secret: &SecretString,
    ) -> Result<(), CredentialError> {
        if secret.expose_secret().trim().is_empty() {
            return Err(CredentialError::InvalidReference(
                "secret value cannot be empty".into(),
            ));
        }
        self.active_store()?.set_secret(key, secret)
    }

    pub fn get_secret(&self, key: &CredentialRef) -> Result<Option<SecretString>, CredentialError> {
        self.active_store()?.get_secret(key)
    }

    pub fn delete_secret(&self, key: &CredentialRef) -> Result<(), CredentialError> {
        self.active_store()?.delete_secret(key)
    }

    pub fn has_secret(&self, key: &CredentialRef) -> Result<bool, CredentialError> {
        self.active_store()?.has_secret(key)
    }

    pub fn masked_preview(&self, key: &CredentialRef) -> Result<Option<String>, CredentialError> {
        Ok(self
            .get_secret(key)?
            .map(|s| mask_secret_str(s.expose_secret())))
    }
}
