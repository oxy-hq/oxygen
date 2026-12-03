//! The environment guard's one question of an environment's planes: does its
//! `workspace-actions` plane hold the three held surfaces (start and cancel an
//! agent ask, start an automation run), or refuse them? Asked by the guard in
//! `oxy-host-dispatch` (`custom_app_env_request`) and answered by
//! `oxy-custom-apps`, which reads the planes; the trait sits here, below both,
//! so neither names the other (domain CA6).

use async_trait::async_trait;
use http::HeaderMap;

use crate::custom_app_environment::AppEnvironment;

/// Whether the `workspace-actions` plane of an environment is `held`.
#[async_trait]
pub trait WorkspaceActions: Send + Sync {
    /// `Ok(true)`: the plane of `environment`, for the app the request names,
    /// is `held`. `Ok(false)`: it is `refused`, or the request names no app
    /// (the guard then answers as it always did, `403`). `Err(detail)`: the
    /// plane could not be read; the request is refused and the defaults are
    /// never a fallback for a choice nobody could read.
    async fn held(&self, headers: &HeaderMap, environment: &AppEnvironment)
    -> Result<bool, String>;

    /// `Ok(true)`: the plane is `preview`, so the bundle's automation runs are
    /// real and their cancel may pass (the host dispatch's `is_preview_run_cancel`). The same
    /// `Err` as [`Self::held`]. A lookup that previews nothing keeps the
    /// default.
    async fn previews(
        &self,
        _headers: &HeaderMap,
        _environment: &AppEnvironment,
    ) -> Result<bool, String> {
        Ok(false)
    }
}
