//! Built-in apps (`internal-docs/catalog-apps.md` §2.6): installs Oxy
//! engineers make, kept current without anyone's hand.
//!
//! - [`ensure::ensure_install`] puts one install of a catalog app in an org,
//!   in its workspace, published to its members.
//! - [`refresh::refresh_store`] brings an install's store to the catalog app's
//!   production files when the store exists, and records where it stands
//!   (`oxy_custom_apps::catalog::install_state`). Provisioning the store is an
//!   operator's act; nothing here makes one.
//!
//! - [`sweep::spawn_sweep`] keeps every *Default* app installed in every org
//!   with a workspace, and refreshes every install that is not `ready`.
//!
//! A release's fan-out (`custom_apps_migrations::migrate_installs`) records
//! the same states.

pub mod ensure;
pub mod refresh;
mod store;
pub mod sweep;

pub use ensure::{Ensured, ensure_install};
pub use refresh::refresh_store;
