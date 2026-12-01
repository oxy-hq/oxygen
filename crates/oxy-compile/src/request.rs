//! A compile a person asks for, in the compile domain's own words, and the
//! port a surface asks through.
//!
//! The vocabulary is here so a route can name it without depending on the
//! crate that runs a compile: what to compile ([`Target`]), why nothing was
//! compiled or queued ([`Refusal`], [`NotFromGit`]), where an operator's
//! compile of `main` reads its files from ([`MainSource`]) and why a commit
//! compile cannot be queued ([`CommitRefusal`]). The answer itself,
//! [`crate::compile_status::CompileState`], and its Postgres read sit beside
//! this module.
//!
//! What runs a compile is `oxy-compile-runtime`'s: it asks GitHub where a
//! branch is, reads a working copy, queues the task. A surface reaches it
//! through [`CompileCommands`], which `oxy-compile-runtime` implements and
//! `oxy-server` hands every holder inside the [`crate::CompileHost`] (domain
//! wave S6). There is no default and no no-op implementation, so a missing
//! wire is a compile error.

use async_trait::async_trait;
use http::StatusCode;
use sea_orm::{DatabaseConnection, DbErr};
use uuid::Uuid;

use crate::RevisionKind;
use crate::compile_status::CompileState;
use crate::push::{Handled, PushEvent};

/// What to compile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target<'a> {
    /// The commit this branch points at now.
    Branch(&'a str),
    /// One commit, by its full 40-character SHA. Always fetched: a working
    /// copy is read by branch, never by commit.
    Commit(&'a str),
}

/// Why nothing was compiled or queued.
#[derive(Debug, thiserror::Error)]
pub enum Refusal {
    #[error("invalid branch: {0}")]
    InvalidBranch(String),
    #[error("{0}")]
    NotACommit(String),
    #[error(
        "a {0} revision cannot be compiled through this call; it compiles staging revisions only"
    )]
    UnsupportedKind(&'static str),
    /// Neither GitHub nor this node's working copy has the branch.
    #[error("{0}")]
    UnknownBranch(String),
    /// A state someone has to fix first: a detached workspace, uncommitted
    /// edits in the branch's worktree, a worktree that cannot be made.
    #[error("{0}")]
    Conflict(String),
    /// GitHub cannot serve the branch and this process has no working copy to
    /// read it from.
    #[error(
        "branch {branch:?} cannot be compiled on this server [{}]: {why}. This server holds \
         no working copy, so it compiles only what is on GitHub — push the branch, or ask \
         again when the node that holds the workspace's files is running",
        why.code()
    )]
    NeedsWorkingCopy { branch: String, why: NotFromGit },
    /// GitHub did not say where the branch is. Asking again may work.
    #[error("could not ask GitHub where branch {branch:?} is: {message}. Try again shortly")]
    GitHubUnavailable { branch: String, message: String },
    #[error("{0}")]
    Internal(String),
}

impl Refusal {
    /// An [`Refusal::Internal`] carrying `error`'s message.
    pub fn internal(error: impl std::fmt::Display) -> Self {
        Self::Internal(error.to_string())
    }

    /// Whether the node that holds the workspace's files could answer what
    /// this process refused.
    pub fn needs_working_copy(&self) -> bool {
        matches!(self, Self::NeedsWorkingCopy { .. })
    }

    pub fn status(&self) -> StatusCode {
        match self {
            Self::InvalidBranch(_) | Self::NotACommit(_) | Self::UnsupportedKind(_) => {
                StatusCode::BAD_REQUEST
            }
            Self::UnknownBranch(_) => StatusCode::NOT_FOUND,
            Self::Conflict(_) | Self::NeedsWorkingCopy { .. } => StatusCode::CONFLICT,
            Self::GitHubUnavailable { .. } => StatusCode::SERVICE_UNAVAILABLE,
            Self::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }
}

impl From<DbErr> for Refusal {
    fn from(error: DbErr) -> Self {
        Self::Internal(format!("database error: {error}"))
    }
}

/// Why GitHub is not where this branch can be compiled from. None of these
/// passes on its own: someone has to push, connect GitHub, or compile once on
/// the node that holds the files. Until then only a working copy has the
/// branch.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NotFromGit {
    #[error("the workspace has no git remote")]
    NoRemote,
    #[error("the workspace's remote {0:?} is not a github.com repository")]
    UnsupportedRemote(String),
    #[error("the workspace has no GitHub connection (an App installation or a token) to read with")]
    NoConnection,
    #[error("GitHub refused the workspace's token for {owner}/{repo} (HTTP {status})")]
    Denied {
        owner: String,
        repo: String,
        status: u16,
    },
    #[error(
        "GitHub has no branch {branch:?} in {owner}/{repo}, or the workspace's connection \
         cannot see that repository"
    )]
    BranchNotFound {
        owner: String,
        repo: String,
        branch: String,
    },
    #[error(
        "the workspace has no compiled revision yet, and its first compile runs on the node \
         that holds its working copy"
    )]
    NothingCompiled,
}

impl NotFromGit {
    /// A stable name for the reason, for a client that branches on it.
    pub fn code(&self) -> &'static str {
        match self {
            Self::NoRemote => "no_git_remote",
            Self::UnsupportedRemote(_) => "unsupported_remote",
            Self::NoConnection => "no_github_connection",
            Self::Denied { .. } => "github_denied",
            Self::BranchNotFound { .. } => "branch_not_pushed",
            Self::NothingCompiled => "nothing_compiled",
        }
    }
}

/// What an operator's compile of `main` will read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MainSource {
    /// The commit GitHub has at the branch head; any pod can compile it.
    Git { git_sha: String, branch: String },
    /// The working copy, on a process that holds one.
    WorkingCopy,
}

/// Why a commit compile cannot be queued, known before anything is queued:
/// the workspace has no GitHub remote, or the SHA is not a full commit id.
/// `code` is the stable name a client branches on, `message` the reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitRefusal {
    pub code: &'static str,
    pub message: String,
}

/// One commit compile to queue: the commit, the branch it is labelled with,
/// the revision kind, and whether a ready revision is promoted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommitCompile<'a> {
    pub git_sha: &'a str,
    pub branch: Option<&'a str>,
    pub kind: RevisionKind,
    pub promote: bool,
}

/// `sha` as a full commit id, lowercased, or `None` when it is anything else
/// (a branch name, an abbreviation, empty). A branch name or an abbreviation
/// would fetch — GitHub resolves either — and then label the revision with a
/// name that moves, which defeats the `(workspace_id, git_sha)` dedupe.
pub fn full_commit_sha(sha: &str) -> Option<String> {
    let sha = sha.trim();
    let is_full = sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit());
    is_full.then(|| sha.to_ascii_lowercase())
}

/// The compiles a surface asks for: a branch compile a person waits on, an
/// operator's compile of `main` or of one commit, the first compile of an
/// imported repository, and a verified GitHub `push` delivery.
///
/// Each method has the contract of the `oxy-compile-runtime` function it is
/// named after (`request::compile`, `request::main_source`,
/// `git::validate_request`, `git::enqueue`,
/// `reconcile::enqueue::enqueue_import_compile`, `reconcile::push::handle`).
/// One production adapter, that crate's `host::CompileRuntimeCommands`.
#[async_trait]
pub trait CompileCommands: Send + Sync {
    /// Compile `target` of `workspace` as `kind`, or answer with what already
    /// exists. Returns once the task is queued.
    async fn compile(
        &self,
        db: &DatabaseConnection,
        workspace: &entity::workspaces::Model,
        target: Target<'_>,
        kind: RevisionKind,
    ) -> Result<CompileState, Refusal>;

    /// Where a compile of `workspace`'s `branch` (its default branch when
    /// `None`) reads its files from. `owns_working_copy` is whether this
    /// process can claim a working-copy compile.
    async fn main_source(
        &self,
        workspace: &entity::workspaces::Model,
        branch: Option<&str>,
        owns_working_copy: bool,
    ) -> Result<MainSource, Refusal>;

    /// The normalised SHA of a commit compile that can be queued, or why it
    /// cannot: the workspace has no GitHub remote, or `git_sha` is not a full
    /// commit id. Touches no GitHub.
    async fn validate_commit_compile(
        &self,
        db: &DatabaseConnection,
        workspace_id: Uuid,
        git_sha: Option<&str>,
    ) -> Result<String, CommitRefusal>;

    /// Queue `commit` of `workspace_id`, fetched from git by whichever pod
    /// claims it. Returns the task id.
    async fn enqueue_commit_compile(
        &self,
        db: &DatabaseConnection,
        workspace_id: Uuid,
        commit: CommitCompile<'_>,
    ) -> Result<String, DbErr>;

    /// Queue the first compile of a repository the GitHub import just
    /// connected: commit `git_sha`, the head of `branch`. Best-effort.
    async fn enqueue_import_compile(
        &self,
        db: &DatabaseConnection,
        workspace_id: Uuid,
        git_sha: String,
        branch: String,
    );

    /// Act on one verified `push` delivery.
    async fn handle_push(
        &self,
        db: &DatabaseConnection,
        push: &PushEvent,
    ) -> Result<Handled, DbErr>;
}

#[cfg(test)]
mod tests {
    use super::full_commit_sha;

    #[test]
    fn only_a_full_commit_id_is_a_commit() {
        let sha = "0123456789ABCDEF0123456789abcdef01234567";
        let lower = sha.to_ascii_lowercase();
        assert_eq!(full_commit_sha(sha), Some(lower.clone()));
        let padded = format!("  {sha}\n");
        assert_eq!(full_commit_sha(&padded), Some(lower));
        let too_long = format!("{sha}0");
        let not_hex = sha.replace('A', "g");
        let nots: [&str; 6] = ["", "main", "0123456", &sha[..39], &too_long, &not_hex];
        for not in nots {
            assert_eq!(full_commit_sha(not), None, "{not:?}");
        }
    }
}
