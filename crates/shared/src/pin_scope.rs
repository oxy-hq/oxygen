//! The request's revision pin and the staging pin: run a future under a pinned
//! revision, and read the pin back from code that is not handed it.
//!
//! In the kernel since depth E10 (they were `oxy_surface_core::compiled_reader`'s
//! revision pin and `oxy_surface_core::staging_pin_scope`): two task-locals and
//! their scope and read functions, with no dependency, so the compile-boundary
//! readers (`oxy_compile_runtime::compiled_reader`,
//! `oxy_workspace_runtime::preagg_context`) and the crates that scope a request
//! (`oxy-workspace-runtime`, `oxy-api-custom-apps`) can all name them without
//! `oxy-surface-core`. Resolving WHICH revision to pin stays in `compiled_reader`;
//! the publish-time and pin logic is in `oxy_custom_apps::staging_pin`.

use uuid::Uuid;

tokio::task_local! {
    /// Request-scoped revision pin. Set once by `workspace_middleware` for the
    /// duration of an HTTP request (via [`with_pinned_revision`]); read at the
    /// single resolver choke-point `oxy_compile_runtime::compiled_reader`'s `open_compiled_revision`. With it set,
    /// every reader in one request shares ONE revision — so a promotion landing
    /// mid-request can never produce a torn read (config from revision N, app
    /// from N+1). It is **read-consistency request context**, not pipeline
    /// state: absent outside an HTTP request (background tasks, spawned
    /// sub-tasks), the readers fall back to per-call resolution unchanged.
    ///
    /// The inner `Option<Uuid>` distinguishes "pinned to revision X" (`Some`)
    /// from "pinned to no revision — read FS" (`None`); the task-local being
    /// *present at all* is what makes a reader trust the pin instead of
    /// re-resolving.
    static PINNED_REVISION: Option<Uuid>;
}

/// Run `fut` with the request's revision pinned. `pinned` is the result of a
/// single `oxy_compile_runtime::compiled_reader::resolve_request_revision` call at request entry.
pub async fn with_pinned_revision<F, T>(pinned: Option<Uuid>, fut: F) -> T
where
    F: std::future::Future<Output = T>,
{
    PINNED_REVISION.scope(pinned, fut).await
}

/// The pin [`with_pinned_revision`] set for this task: `None` outside one (a
/// background task, a spawned sub-task), `Some(None)` when the request reads
/// the filesystem everywhere, `Some(Some(id))` when it reads revision `id`.
pub fn pinned_revision() -> Option<Option<Uuid>> {
    PINNED_REVISION.try_with(|p| *p).ok()
}

tokio::task_local! {
    /// The staging revision this task is pinned to — set only by
    /// [`with_staging_pin`], never by the ordinary promoted-revision pin. Lets
    /// code that is not handed the pin still hold the staging rules: the rollup
    /// short-circuit is skipped (`preagg_context`) and result caches are
    /// partitioned ([`cache_partition`]).
    static STAGING_PIN: Uuid;
}

/// Run `fut` with every compile-boundary read pinned to `pin` — or unchanged
/// when `pin` is `None`.
///
/// Use this rather than calling [`with_pinned_revision`]
/// directly: there, `Some(None)` scoped means "this request reads the
/// FILESYSTEM everywhere", which on a replica is a 503. "No pin" has to mean
/// "don't scope at all", and this is the one place that says so.
///
/// Two callers: a custom-app draft build's data-plane reads, and a staff
/// workspace preview (`server::previews`), which pins a staging revision for a
/// whole `/api/{workspace_id}/…` request. Both get the same rules inside the
/// scope — see [`current_staging_pin`].
pub async fn with_staging_pin<F, T>(pin: Option<Uuid>, fut: F) -> T
where
    F: std::future::Future<Output = T>,
{
    match pin {
        Some(revision_id) => {
            STAGING_PIN
                .scope(revision_id, with_pinned_revision(Some(revision_id), fut))
                .await
        }
        None => fut.await,
    }
}

/// The staging revision the current task is pinned to, if any. `None` outside
/// [`with_staging_pin`] — including in a task spawned from inside it, which is
/// why background work can never see one.
pub fn current_staging_pin() -> Option<Uuid> {
    STAGING_PIN.try_with(|pin| *pin).ok()
}

/// The result-cache partition for a request carrying `staging_pin`: `""` on
/// live, `staging-pin:<uuid>` on a pinned staging request, so a branch's answer
/// never serves live users and live's never answers the staging preview.
///
/// The one statement of the rule. Every result-cache key goes through it —
/// [`cache_partition`] for code that reads the pin from the task, and
/// `oxy_workspace_runtime::result_cache::scope_for` (a re-export) for the
/// data-plane routes and the semantic boundary, which hold the gate's
/// `staging_pin`. A second copy that drifted would be a live/staging data
/// leak, not a build error.
pub fn scope_for(staging_pin: Option<Uuid>) -> String {
    staging_pin
        .map(|pin| format!("staging-pin:{pin}"))
        .unwrap_or_default()
}

/// The result-cache partition for the current task: [`scope_for`] of the pin
/// this task runs under.
pub fn cache_partition() -> String {
    scope_for(current_staging_pin())
}

#[cfg(test)]
mod tests {
    use super::*;

    // The pin's effect on the rollup short-circuit, with `cache_partition`
    // beside it, is pinned in `oxy_workspace_runtime::preagg_context`'s tests
    // (`inside_a_staging_pin_rollups_are_skipped_and_caches_partitioned`):
    // `preagg_context` went there in depth E10.

    /// The result-cache partition rule, pinned: live is `""` and a pinned
    /// staging request is `staging-pin:<uuid>`. Every result-cache key — the
    /// data-plane routes, the semantic boundary and [`cache_partition`] — is
    /// built from this one function, so a change here is a change to all of
    /// them at once.
    #[test]
    fn scope_for_is_empty_on_live_and_names_the_pin_on_staging() {
        let pin = Uuid::new_v4();
        assert_eq!(scope_for(None), "");
        assert_eq!(scope_for(Some(pin)), format!("staging-pin:{pin}"));
        assert_ne!(scope_for(Some(pin)), scope_for(None));
        assert_ne!(scope_for(Some(pin)), scope_for(Some(Uuid::new_v4())));
    }
}
