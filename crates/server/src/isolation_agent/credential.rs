//! The model proxy's credential source: one seam, one implementation.
//!
//! The implementation reads the workspace's `ANTHROPIC_API_KEY` from its
//! secrets store, the lookup every other model call makes. Whether product
//! traffic may be paid with a subscription token is a terms question for a
//! person, so nothing here is built for it; another source is another
//! implementation of [`ModelCredentials`].

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use uuid::Uuid;

/// A provider key. Never shown by `Debug` or logs.
#[derive(Clone, PartialEq, Eq)]
pub struct ApiKey(Arc<str>);

impl ApiKey {
    pub fn new(key: impl Into<Arc<str>>) -> Self {
        Self(key.into())
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for ApiKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ApiKey(..)")
    }
}

/// Why no key: said to the run's log, never to the guest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CredentialError {
    Missing,
    Workspace(String),
}

impl fmt::Display for CredentialError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Missing => f.write_str("no model key is configured for this workspace"),
            Self::Workspace(why) => write!(f, "the workspace could not be opened: {why}"),
        }
    }
}

/// Where a workspace's model key comes from.
#[async_trait]
pub trait ModelCredentials: Send + Sync {
    async fn credential(&self, workspace_id: Uuid) -> Result<ApiKey, CredentialError>;
}

/// The one implementation: the workspace's `ANTHROPIC_API_KEY` secret, through
/// the workspace context the other drivers build.
pub struct WorkspaceSecretCredentials {
    pub db: sea_orm::DatabaseConnection,
    pub host: oxy_workspace_runtime::runtime_host::RuntimeHost,
}

#[async_trait]
impl ModelCredentials for WorkspaceSecretCredentials {
    async fn credential(&self, workspace_id: Uuid) -> Result<ApiKey, CredentialError> {
        use agentic_runtime::platform::ProjectHost;
        let ctx = oxy_workspace_runtime::driver_ctx::build_workspace_ctx(
            workspace_id,
            &self.db,
            &self.host,
        )
        .await
        .ok_or_else(|| CredentialError::Workspace("no workspace context".to_string()))?;
        ctx.resolve_secret(oxy_config::constants::ANTHROPIC_API_KEY_VAR)
            .await
            .filter(|k| !k.trim().is_empty())
            .map(|k| ApiKey::new(k.trim()))
            .ok_or(CredentialError::Missing)
    }
}

/// How long a resolved key is reused. Short, so a rotated key is picked up
/// within a minute; the proxy asks per call, from any worker, and building a
/// workspace context for each one would be wasteful.
const KEY_TTL: Duration = Duration::from_secs(60);

/// A [`ModelCredentials`] that keeps each workspace's key for [`KEY_TTL`].
/// Only a key that resolved is kept; a failure is asked again.
pub struct CachedCredentials {
    inner: Arc<dyn ModelCredentials>,
    keys: Mutex<HashMap<Uuid, (ApiKey, Instant)>>,
}

impl CachedCredentials {
    pub fn new(inner: Arc<dyn ModelCredentials>) -> Self {
        Self {
            inner,
            keys: Mutex::new(HashMap::new()),
        }
    }
}

#[async_trait]
impl ModelCredentials for CachedCredentials {
    async fn credential(&self, workspace_id: Uuid) -> Result<ApiKey, CredentialError> {
        let now = Instant::now();
        {
            let keys = self.keys.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some((key, at)) = keys.get(&workspace_id)
                && now.duration_since(*at) < KEY_TTL
            {
                return Ok(key.clone());
            }
        }
        let key = self.inner.credential(workspace_id).await?;
        let mut keys = self.keys.lock().unwrap_or_else(PoisonError::into_inner);
        keys.retain(|_, (_, at)| now.duration_since(*at) < KEY_TTL);
        keys.insert(workspace_id, (key.clone(), now));
        Ok(key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_never_shows_in_debug() {
        let k = ApiKey::new("sk-ant-secret");
        assert!(!format!("{k:?}").contains("secret"));
        assert_eq!(k.expose(), "sk-ant-secret");
    }
}
