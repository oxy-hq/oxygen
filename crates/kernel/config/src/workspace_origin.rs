//! Where a workspace's config was read from, and what a missing `config.yml`
//! means to the caller that asked: vocabulary the workspace manager (`oxy`) and
//! the workspace ports ([`crate::workspace_source`]) share. Moved here from
//! `oxy_config_loader::config::{manager, builder}` in depth G4a (wave G); `oxy` re-exports
//! both at their old paths.

use uuid::Uuid;

/// The source a manager's config came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Disk,
    Compiled {
        workspace_id: Uuid,
        revision_id: Uuid,
    },
}

/// What a missing or unreadable `config.yml` means to this caller.
///
/// `Fail` is for anything that needs a real workspace — `oxy run`, the compile
/// worker. `Empty` is for surfaces that must still render for a workspace with
/// no config yet, notably first-run onboarding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnMissing {
    Fail,
    Empty,
}
