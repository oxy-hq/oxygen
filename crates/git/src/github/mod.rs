//! The GitHub REST client: repositories, branches, commits, tarballs, OAuth
//! code exchange and GitHub App installation tokens, over
//! `oxy_shared::http`.
//!
//! Moved here from `oxy::github` in depth G0d (wave G, G-DESIGN F7), beside the
//! git CLI client, so the crates below `oxy` that talk to GitHub can name it.
//! Resolving a workspace's token ([`workspace_token`], over a connection the
//! caller passes) followed in depth G3a. `oxy::github` re-exports this
//! module's items at their old paths for one release.

pub mod app_auth;
pub mod branch_head;
pub mod client;
pub mod default_branch;
pub mod tarball;
pub mod types;
pub mod workspace_token;

pub use app_auth::*;
pub use branch_head::BranchHeadError;
pub use client::*;
pub use default_branch::DefaultBranchError;
pub use tarball::{TarballError, transport_error};
pub use types::*;

/// The GitHub API base URL from `GITHUB_API_URL`, defaulting to
/// `https://api.github.com`. `oxy::github::GitHubEnv::github_api_url` reads it
/// through here.
pub fn github_api_url() -> String {
    std::env::var("GITHUB_API_URL").unwrap_or_else(|_| "https://api.github.com".to_string())
}
