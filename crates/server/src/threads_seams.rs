//! Chat's background job: the delivery listener (`chat_delivery_listener`,
//! which `serve`'s boot check refuses to start without,
//! `CHAT_BACKGROUND_JOBS`).
//!
//! Built here, at the composition root, since domain S2-e (2026-12-03); it was
//! `oxy_api_threads::background()`, and moved with `listener` out of
//! `oxy-surface-core`, as `custom_apps_seams` builds the custom-app tail's.
//!
//! It rides the task router's connection settings — the same factory and TLS
//! posture, built from the same environment ([`crate::listener`]). Two people
//! in one channel are routinely on different replicas, so an in-process bus
//! would deliver a message to whoever happened to hit the replica that
//! accepted the POST and to nobody else — invisible on a dev box, total in
//! production. Started once per process
//! (`oxy_api_threads::chat::delivery::start_listener` guards it), whatever the
//! caller does, and bound to the process's shutdown signal. Returns no handle:
//! nothing needs flushing on shutdown.

use oxy_surface_core::seams::BackgroundSeam;

pub(crate) fn background() -> Vec<BackgroundSeam> {
    vec![BackgroundSeam {
        name: "chat_delivery_listener",
        start: |deps| {
            use crate::listener::{listener_factory_from_env, listener_tls_verification_from_env};
            match (
                listener_factory_from_env(),
                listener_tls_verification_from_env(),
            ) {
                (Ok(factory), Ok(tls)) => oxy_api_threads::chat::delivery::start_listener(
                    factory,
                    tls,
                    deps.shutdown.clone(),
                ),
                (Err(e), _) | (_, Err(e)) => {
                    tracing::warn!(error = %e, "chat delivery listener not started")
                }
            }
            None
        },
    }]
}

#[cfg(test)]
mod tests {
    /// The name `serve`'s boot check (`CHAT_BACKGROUND_JOBS`) refuses to
    /// start without; the two must agree, or every serve process refuses to
    /// boot. Moved from `oxy-api-threads`' tests with the seam (domain S2-e).
    #[test]
    fn the_background_job_is_the_chat_delivery_listener() {
        let names: Vec<&str> = super::background().iter().map(|b| b.name).collect();
        assert_eq!(names, ["chat_delivery_listener"]);
    }
}
