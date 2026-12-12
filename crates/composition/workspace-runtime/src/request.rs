//! The workspace request: what `/api/{workspace_id}/…` runs before a handler.
//!
//! Down from `oxy-app` on 2026-11-22 (decompose W7), and re-exported there at
//! the old paths (`server::api::middlewares::{workspace_context,
//! workspace_extractor}`, `server::factory_access`, `server::previews::read_only`):
//!
//! * [`workspace_context`] — the workspace middleware: it authorizes the
//!   caller, pins the revision the request reads, and builds the
//!   `OxyProjectContext` the handler is handed. The workspace-manager
//!   extractors it feeds (`WorkspaceManagerReadOnly`/`WorkingCopy`/`Missing`)
//!   moved to `oxy_config_loader::adapters::workspace::extract` in depth G4b, and are
//!   `oxy_workspace_request::workspace_manager`'s since domain S7-3a (oxy's
//!   were deleted in S7-5).
//! * The workspace row it leaves behind, as a handler takes it, and the other
//!   extractors over what it leaves: `oxy-workspace-request`'s since domain S3
//!   (decision B), which this crate does not name.
//! * [`factory_access`] — the Factory's route lists and the gate the
//!   middleware applies to them. Always enforced.
//! * [`preview_read_only`] — the preview read-only guard the middleware
//!   calls on a request pinned to a preview: the table (back from
//!   `oxy_previews::read_only` in depth E4) and its axum adapter.
//! * [`preview_pin`] — which requests are served from a preview, and the
//!   headers that say so (back from `oxy_previews::pin` in depth E4).
//! * `preview_pin_authz` — the pin as the middleware applies it, with the
//!   staff check it hands [`preview_pin::for_request`].
//! * `membership_rows` — the person's `org_members` and `workspace_members`
//!   rows the middleware derives the workspace role from, read at once.

mod authz_port;
pub mod factory_access;
pub mod host_state;
mod membership_rows;
pub mod preview_pin;
mod preview_pin_authz;
pub mod preview_read_only;
pub mod workspace_context;
