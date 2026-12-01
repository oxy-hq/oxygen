//! The part of a GitHub `push` delivery the compile domain reads, and what
//! handling one did.
//!
//! The receiver (`oxy-api-github`'s `webhook`) parses the payload into a
//! [`PushEvent`] and hands it to [`crate::request::CompileCommands::handle_push`];
//! `oxy-compile-runtime`'s `reconcile::push` decides which workspaces it
//! concerns and queues their compiles. The matching rules that read only the
//! payload are here, on the type: the branch, the head commit, the repository
//! and the changed paths.

use serde::Deserialize;

use crate::request::full_commit_sha;

const BRANCH_REF_PREFIX: &str = "refs/heads/";

/// A payload's `commits` is capped (GitHub's documentation has said both 20 and
/// 2,048), and a push at the cap has been cut off. Below the smaller figure the
/// list is taken as complete; at or above it, it is not.
pub const COMPLETE_COMMIT_LIST_BELOW: usize = 20;

/// Changed paths past which a payload is assumed to be truncated rather than
/// complete. A push that touches this much is not a case for narrowing.
pub const COMPLETE_PATH_LIST_BELOW: usize = 3_000;

/// The part of GitHub's `push` payload this reads.
#[derive(Debug, Clone, Deserialize)]
pub struct PushEvent {
    #[serde(rename = "ref")]
    pub git_ref: String,
    #[serde(default)]
    pub deleted: bool,
    /// The commit the ref points at after the push. All zeros on a deletion.
    #[serde(default)]
    pub after: String,
    pub repository: PushRepository,
    #[serde(default)]
    pub commits: Vec<PushCommit>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PushRepository {
    /// `owner/name`.
    pub full_name: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct PushCommit {
    #[serde(default)]
    pub added: Vec<String>,
    #[serde(default)]
    pub modified: Vec<String>,
    #[serde(default)]
    pub removed: Vec<String>,
}

impl PushEvent {
    /// The branch pushed, or `None` for a tag or any other ref.
    pub fn branch(&self) -> Option<&str> {
        self.git_ref
            .strip_prefix(BRANCH_REF_PREFIX)
            .filter(|b| !b.is_empty())
    }

    /// The commit the branch now points at, or `None` for a deletion and for
    /// anything that is not a full commit id.
    pub fn head(&self) -> Option<String> {
        if self.deleted || self.after.bytes().all(|b| b == b'0') {
            return None;
        }
        full_commit_sha(&self.after)
    }

    /// Whether the payload names `owner/repo`. GitHub treats both as case
    /// insensitive.
    pub fn is_for(&self, owner: &str, repo: &str) -> bool {
        self.repository
            .full_name
            .split_once('/')
            .is_some_and(|(o, r)| o.eq_ignore_ascii_case(owner) && r.eq_ignore_ascii_case(repo))
    }

    /// Every path the push changed, or `None` when the payload cannot be
    /// trusted to list them all: no commits (a branch created at an existing
    /// commit, or a force push to one), or a list long enough that GitHub
    /// would have cut it off.
    pub fn changed_paths(&self) -> Option<impl Iterator<Item = &str>> {
        if self.commits.is_empty() || self.commits.len() >= COMPLETE_COMMIT_LIST_BELOW {
            return None;
        }
        let total: usize = self
            .commits
            .iter()
            .map(|c| c.added.len() + c.modified.len() + c.removed.len())
            .sum();
        if total >= COMPLETE_PATH_LIST_BELOW {
            return None;
        }
        Some(self.commits.iter().flat_map(|c| {
            c.added
                .iter()
                .chain(&c.modified)
                .chain(&c.removed)
                .map(String::as_str)
        }))
    }

    /// Whether the push may have changed files under `subdir`. `None` is the
    /// repository root, or a workspace nobody has recorded a subdirectory
    /// for; either way every path is its path.
    pub fn touches(&self, subdir: Option<&str>) -> bool {
        let Some(subdir) = subdir
            .map(|s| s.trim_matches('/'))
            .filter(|s| !s.is_empty())
        else {
            return true;
        };
        match self.changed_paths() {
            None => true,
            Some(mut paths) => paths.any(|p| {
                p.strip_prefix(subdir)
                    .is_some_and(|rest| rest.starts_with('/'))
            }),
        }
    }
}

/// Why a delivery did nothing, or what it did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Handled {
    /// Nothing was looked at.
    Ignored(&'static str),
    /// `matched` workspaces were on this repository and branch; for
    /// `queued` of them the head was neither served nor already compiled, so
    /// a compile went to the deduped enqueue (which may still decline it).
    /// `queued` also counts the workspaces whose custom-app environments are
    /// pinned to the branch and had a compile queued for them
    /// (`oxy-compile-runtime`'s `reconcile::env_pins::on_branch_push`), which
    /// need not be `matched`.
    Matched { matched: usize, queued: usize },
}

impl Handled {
    /// One line for the delivery's response body, which GitHub shows under
    /// the app's "Recent deliveries".
    pub fn describe(&self) -> String {
        match self {
            Self::Ignored(why) => format!("ignored: {why}"),
            Self::Matched { matched, queued } => {
                format!("{matched} workspace(s) match; {queued} handed to the compile queue")
            }
        }
    }
}
