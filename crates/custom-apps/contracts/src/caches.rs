//! The custom-app serve caches, as another domain invalidates them.
//!
//! The serve path keeps per-process TTL caches (60 s) of who may open which
//! app and which rows an `(org slug, app slug)` resolves to. A mutation
//! elsewhere (a membership or role, a team grant, an org rename, the staff
//! lockdown) that must take effect at once calls one of these after it
//! commits; without it the old answer keeps working on this replica until the
//! TTL runs out.
//!
//! Synchronous on purpose: the caches are this process's memory, so the call
//! has to run here, on the request that wrote, not as a queued task another
//! process picks up. Implemented by `oxy-custom-apps`
//! (`cache::ReplicaAppCacheInvalidation`); `oxy-server` hands it to each caller
//! as a required router argument or state field.

use uuid::Uuid;

/// The custom-app serve caches on **this replica**. Each method clears what a
/// committed mutation made stale. Cheap and infallible.
pub trait AppCacheInvalidation: Send + Sync {
    /// Every cached `(user, app)` access verdict, and the data-plane gate's
    /// memoised terms: who may open an app changed (a role, a grant, a
    /// suspension, a publish, the staff lockdown).
    fn access_changed(&self);

    /// One app's cached resolution, found by its id, and its installs.
    fn app_changed(&self, app_id: Uuid);

    /// Every cached resolution of one org's apps, by the org's slug. A rename
    /// passes the **old** slug: that is the key the entries were cached under.
    fn org_changed(&self, org_slug: &str);

    /// Every cached resolution on the replica: for a mutation that does not
    /// know which org or app it affected.
    fn all_apps_changed(&self);
}
