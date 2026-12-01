//! The UniFi Site Manager inventory, as onboarding and the public-IP resync
//! read it.
//!
//! The domain names only what it reads: the hosts (consoles) an API key can
//! see, each host's devices, and which of those are cameras. The client
//! (`oxy-unifi`) sits beside this domain as infrastructure, so it is reached
//! through these traits and never imported (domain phase, wave D); the
//! adapter is `oxy_api_cameras::unifi`.

use async_trait::async_trait;
use thiserror::Error;

/// Why a UniFi call failed. The three the routes answer with their own
/// status keep their payload; everything else is [`UnifiError::Other`] with
/// the client's own message, so the text a caller sees is unchanged.
#[derive(Debug, Error)]
pub enum UnifiError {
    /// 401 / 403: the key is invalid or lacks permission (an admin-level
    /// key on the connector proxy). Answered 403.
    #[error("forbidden: {0}")]
    Forbidden(String),
    /// Answered 404.
    #[error("not found: {0}")]
    NotFound(String),
    /// Answered 429.
    #[error("rate limited (retry after {retry_after_secs:?}s)")]
    RateLimited { retry_after_secs: Option<u64> },
    /// Transport, decode, an unexpected status, a bad base URL. Answered 502.
    #[error("{0}")]
    Other(String),
}

/// A UniFi console (`/v1/hosts`), with the fields the domain reads.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UnifiHost {
    /// The console id (the connector proxy's `console_id`).
    pub id: String,
    /// The console's public IP, when UniFi reports one.
    pub ip_address: Option<String>,
    /// `reportedState.name`.
    pub name: Option<String>,
    /// `reportedState.hostname`.
    pub hostname: Option<String>,
    /// `reportedState.timezone`.
    pub timezone: Option<String>,
    /// `reportedState.hardware.shortname`.
    pub hardware_shortname: Option<String>,
}

/// One host's devices (`/v1/devices`, grouped by host).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UnifiDeviceGroup {
    pub host_id: String,
    pub devices: Vec<UnifiDevice>,
}

/// A device on a console, with the fields the domain reads.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UnifiDevice {
    /// The Protect ObjectId.
    pub id: String,
    pub name: Option<String>,
    pub mac: Option<String>,
    pub shortname: Option<String>,
    /// `"online"` when it is.
    pub status: Option<String>,
    /// A Protect camera, not a display-only Viewport. The client's
    /// heuristic, decided by the adapter.
    pub is_camera: bool,
}

/// The inventory one API key can read.
#[async_trait]
pub trait UnifiInventory: Send + Sync {
    /// Every console the key can see.
    async fn list_hosts(&self) -> Result<Vec<UnifiHost>, UnifiError>;
    /// Every device, grouped by console.
    async fn list_devices(&self) -> Result<Vec<UnifiDeviceGroup>, UnifiError>;
    /// One console, with its detail.
    async fn get_host(&self, host_id: &str) -> Result<UnifiHost, UnifiError>;
}

/// Opens the inventory for an API key. A factory, because the key is the
/// workspace's (or the request body's) and is only known per call.
pub trait UnifiConnector: Send + Sync {
    /// `Err` when no client can be built for this key.
    fn connect(&self, api_key: String) -> Result<Box<dyn UnifiInventory>, UnifiError>;
}
