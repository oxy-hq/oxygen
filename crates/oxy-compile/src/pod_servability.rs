//! What a pod with no working copy can do with a workspace: whether anything
//! compiled can be pinned for it ([`servability`]).
//!
//! **The rule: a database is never a property of the whole workspace.** A
//! compiled workspace is served by any pod, whatever its databases are. A
//! database this pod cannot open fails the queries that name it, and only
//! those, and says which database it is. It never routes a request elsewhere
//! and never refuses one that does not query it. INC-174 and INC-175 broke
//! that rule: one file DuckDB in a workspace's config sent every custom-app
//! function call on the workspace to the Factory, and with the Factory at zero
//! replicas every one answered 503, though none of them read that database.
//! [`Servability`] has no variant for a database, so nothing can bring that
//! back without changing this type. Which database a query needs the working
//! copy for is `oxy-api-world-model`'s `graph::working_copy`, its one caller.
//!
//! Callers of [`servability`]: `invocation_placement` (in
//! `oxy-api-custom-apps`), which refuses or replays a custom-app function call
//! only when nothing is compiled.
//!
//! In this crate since domain S2-f3 (2026-12-04), beside the compiled-revision
//! port it reads ([`crate::CompiledRevisions`]): it judges compiled revisions,
//! so it is the compile domain's. It was `oxy-surface-core`'s `pods::servability`
//! from decompose G3 until then. Not [`crate::servability`], which asks whether
//! a revision's compiled config loads at all.

use uuid::Uuid;

/// What a pod with no working copy can do with a workspace.
///
/// There is deliberately no variant for "a database in the config is a file
/// in the working copy". A compiled workspace is served by any pod whatever
/// its databases hold; a query against one this pod cannot open fails by
/// itself, naming the database. Answering for the whole workspace from one
/// database is what INC-174 and INC-175 were.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Servability {
    /// A compiled revision this request can pin: any pod serves it.
    Anywhere,
    /// Nothing promoted, or nothing pinnable just now: the only `config.yml`
    /// is the working copy's. A compile changes that.
    NotCompiled,
}

/// Whether a pod with no working copy can serve `workspace_id`.
///
/// Reads the revision a request would be pinned to
/// (`CompiledRevisions::resolve_request_revision`, last-known-good walk and the
/// "its config deserialises" check included), so it judges the revision the
/// caller is about to build from. The read goes through the
/// `CompiledRevisions` port the caller holds (domain S2-f).
pub async fn servability(
    revisions: &dyn crate::CompiledRevisions,
    workspace_id: Uuid,
) -> Servability {
    match revisions.resolve_request_revision(workspace_id, None).await {
        Some(_) => Servability::Anywhere,
        None => Servability::NotCompiled,
    }
}
