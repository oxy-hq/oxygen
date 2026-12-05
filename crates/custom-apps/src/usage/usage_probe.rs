//! The token a request on `/fn` or `/logs` authenticated with, noted for the
//! usage count the surface takes when the request ends
//! (`oxy_api_custom_apps::usage::usage_probe::UsageProbe`). Beside
//! [`crate::agent`], which holds the token's admission rules. The count itself
//! moved to the surface (domain CA5): it records into `oxy-authn`'s usage
//! accumulator and names the telemetry span field, and this crate names
//! neither.

use std::future::Future;

use uuid::Uuid;

tokio::task_local! {
    /// The API token the request in flight authenticated with, for
    /// [`counting`]. Set by [`seen`], inside that scope only.
    static SEEN: std::cell::Cell<Option<Uuid>>;
}

/// Note the token a request authenticated with, for the count taken when the
/// request ends. A no-op for a session (`None`), and outside [`counting`].
pub fn seen(token_id: Option<Uuid>) {
    if let Some(token_id) = token_id {
        let _ = SEEN.try_with(|slot| slot.set(Some(token_id)));
    }
}

/// Run `work` in a scope [`seen`] writes to: its output, and the token the
/// request authenticated with, if one did.
pub async fn counting<F: Future>(work: F) -> (F::Output, Option<Uuid>) {
    SEEN.scope(std::cell::Cell::new(None), async move {
        let output = work.await;
        (output, SEEN.with(std::cell::Cell::get))
    })
    .await
}
