pub mod error;
pub mod store;

pub use error::CredentialError;
pub use secrecy::{ExposeSecret, SecretString};
pub use store::{
    CredentialBackendMode, CredentialManager, CredentialRef, CredentialStatus, CredentialStore,
    KEYRING_SERVICE, MemorySessionStore, OsKeyringStore, ProtectedSecret, mask_secret_str,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_session_store_crud_and_redaction() {
        let store = MemorySessionStore::new();
        let fmp_ref = CredentialRef::fmp_default();
        let secret = SecretString::new("fmp_test_super_secret_9876".to_string().into_boxed_str());

        assert_eq!(store.mode(), CredentialBackendMode::MemorySessionOnly);
        assert!(!store.has_secret(&fmp_ref).unwrap());

        store.set_secret(&fmp_ref, &secret).unwrap();
        assert!(store.has_secret(&fmp_ref).unwrap());

        let loaded = store.get_secret(&fmp_ref).unwrap().unwrap();
        assert_eq!(loaded.expose_secret(), "fmp_test_super_secret_9876");

        let debug_str = format!("{:?}", store);
        assert!(!debug_str.contains("fmp_test_super_secret_9876"));
        assert!(debug_str.contains("entry_count: 1"));

        store.delete_secret(&fmp_ref).unwrap();
        assert!(!store.has_secret(&fmp_ref).unwrap());
    }

    #[test]
    fn protected_secret_never_leaks_in_debug_or_display() {
        let secret = ProtectedSecret::new("sk-ant-secret-key-abcd1234");
        assert_eq!(format!("{secret:?}"), "[REDACTED]");
        assert_eq!(format!("{secret}"), "[REDACTED]");
        assert_eq!(secret.masked_preview(), "sk-••••1234");
    }

    #[test]
    fn credential_ref_validation() {
        assert_eq!(CredentialRef::fmp_default().as_str(), "folio/fmp/default");
        let llm = CredentialRef::llm_provider("openai-primary").unwrap();
        assert_eq!(llm.as_str(), "folio/llm/openai-primary");

        assert!(CredentialRef::llm_provider("").is_err());
        assert!(CredentialRef::llm_provider("bad id").is_err());
        assert!(CredentialRef::llm_provider("../etc").is_err());
        assert!(CredentialRef::parse("invalid/key").is_err());
        assert!(CredentialRef::parse("folio/llm/openai").is_ok());
    }

    #[test]
    fn credential_manager_memory_mode_and_consent() {
        let manager = CredentialManager::memory_only();
        let key = CredentialRef::llm_provider("anthropic").unwrap();
        let secret = SecretString::new("sk-ant-api03-abcdef1234".to_string().into_boxed_str());

        manager.set_secret(&key, &secret).unwrap();
        assert_eq!(
            manager.masked_preview(&key).unwrap().as_deref(),
            Some("sk-••••1234")
        );

        // 验证 OsKeyringStore::probe_status 不会 panic（无论当前无头环境是否有 Secret Service）
        let _probe = OsKeyringStore::probe_status();
    }
}
