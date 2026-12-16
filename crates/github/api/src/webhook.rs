//! `POST /api/webhooks/github` — the GitHub App's webhook receiver.
//!
//! Today it acts on one event, `push`: a pushed default branch queues a commit
//! compile for every workspace on that repository (the [`CompileHost`]'s
//! `handle_push`, which is `oxy-compile-runtime`'s `reconcile::push`, wired by
//! `oxy-server`; domain wave S6), so a merged
//! pull request reaches production without anyone clicking Compile. `ping` is
//! answered so GitHub's "Redeliver"/setup check shows green, and every other
//! event the App may be subscribed to is acknowledged and ignored.
//!
//! Anonymous by necessity, so the sender is authenticated instead: GitHub signs
//! the raw body with the App's webhook secret (`GITHUB_WEBHOOK_SECRET`) and
//! sends it as `X-Hub-Signature-256: sha256=<hex>`. Unconfigured is `404`
//! (the route does not exist on this deployment, as for Stripe), a missing or
//! wrong signature is `401`, and nothing is read from a body before it passes.
//!
//! `FleetOk`: it reads Postgres and queues a task, so any replica serves it.
//! Mounted on `SurfaceSeams::public` ([`crate::public_routes`]), beside the
//! public tree outside the auth stack, where `oxy-app`'s `build_public_routes`
//! mounted it with `route_fleet` until 2026-11-15.
//! A verified push to a workspace's default branch always queues a commit
//! compile; the `compile_reconcile` gate it once shared with the periodic check
//! is retired.
//!
//! **A redelivered push is a no-op.** Each delivery carries an
//! `X-GitHub-Delivery` GUID, and a redelivery the original's. A push is acted
//! on once per id ([`crate::deliveries`], which says why the compile dedupe is
//! not enough), and a repeat answers `200` with nothing done. A push whose
//! handling fails gives its id back, so "Redeliver" retries it. A delivery with
//! no usable id, or one whose id cannot be recorded, is still acted on, with a
//! warning: refusing it would lose the push. `ping` and the ignored events act
//! on nothing, so they record nothing.

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use hmac::{Hmac, KeyInit, Mac};
use oxy_platform::db::establish_connection;
use sha2::Sha256;

use oxy_compile::CompileHost;
use oxy_compile::push::PushEvent;

use crate::deliveries;

/// The App's webhook secret, as set in the GitHub App's settings.
const SECRET_ENV: &str = "GITHUB_WEBHOOK_SECRET";

pub async fn github_webhook(
    State(compile): State<CompileHost>,
    headers: HeaderMap,
    body: Bytes,
) -> (StatusCode, String) {
    let Some(secret) = std::env::var(SECRET_ENV).ok().filter(|s| !s.is_empty()) else {
        tracing::debug!("/webhooks/github called but {SECRET_ENV} is not set");
        return (StatusCode::NOT_FOUND, String::new());
    };
    let signature = headers
        .get("x-hub-signature-256")
        .and_then(|v| v.to_str().ok());
    if !signature_is_valid(secret.as_bytes(), &body, signature) {
        tracing::warn!("github webhook signature invalid");
        return (StatusCode::UNAUTHORIZED, "invalid signature".to_string());
    }
    let event = headers
        .get("x-github-event")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    match event {
        "ping" => (StatusCode::OK, "pong".to_string()),
        "push" => {
            let delivery = headers
                .get("x-github-delivery")
                .and_then(|v| v.to_str().ok());
            handle_push(&compile, &body, deliveries::delivery_id(delivery)).await
        }
        other => (StatusCode::ACCEPTED, format!("ignored: {other} events")),
    }
}

async fn handle_push(
    compile: &CompileHost,
    body: &[u8],
    delivery: Option<&str>,
) -> (StatusCode, String) {
    let push: PushEvent = match serde_json::from_slice(body) {
        Ok(push) => push,
        Err(e) => {
            tracing::warn!(error = %e, "github push payload malformed");
            return (
                StatusCode::BAD_REQUEST,
                format!("invalid push payload: {e}"),
            );
        }
    };
    let db = match establish_connection().await {
        Ok(db) => db,
        Err(e) => {
            tracing::error!(error = %e, "github push: no database connection");
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                "database unavailable".into(),
            );
        }
    };
    let claimed = match delivery {
        Some(id) => match deliveries::claim(&db, id, "push", chrono::Utc::now()).await {
            Ok(true) => Some(id),
            Ok(false) => {
                tracing::info!(
                    target: "compile_reconcile",
                    delivery = %id,
                    repository = %push.repository.full_name,
                    "github push redelivered; already handled"
                );
                return (
                    StatusCode::OK,
                    format!("delivery {id} was already handled; nothing done"),
                );
            }
            Err(e) => {
                tracing::warn!(
                    error = %e, delivery = %id,
                    "github push: could not record the delivery id; handling it anyway"
                );
                None
            }
        },
        None => {
            tracing::warn!(
                repository = %push.repository.full_name,
                "github push carries no usable X-GitHub-Delivery id; a redelivery of it \
                 will be handled again"
            );
            None
        }
    };
    match compile.commands().handle_push(&db, &push).await {
        Ok(handled) => {
            tracing::info!(
                target: "compile_reconcile",
                repository = %push.repository.full_name,
                git_ref = %push.git_ref,
                outcome = %handled.describe(),
                "github push handled"
            );
            (StatusCode::ACCEPTED, handled.describe())
        }
        Err(e) => {
            tracing::error!(error = %e, "github push could not be handled");
            // Give the id back, so a redelivery of this push is acted on.
            if let Some(id) = claimed
                && let Err(e) = deliveries::release(&db, id).await
            {
                tracing::warn!(
                    error = %e, delivery = %id,
                    "github push: could not release the delivery id of a failed push"
                );
            }
            // GitHub does not redeliver on its own; a 500 shows the failure
            // under "Recent deliveries", and the periodic check covers it.
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "could not queue compiles".into(),
            )
        }
    }
}

/// Whether `header` is `sha256=<hex>` of the HMAC-SHA256 of `body` under
/// `secret`. Compared in constant time.
pub fn signature_is_valid(secret: &[u8], body: &[u8], header: Option<&str>) -> bool {
    let Some(provided) = header
        .and_then(|h| h.strip_prefix("sha256="))
        .and_then(|hex| hex::decode(hex).ok())
    else {
        return false;
    };
    let Ok(mut mac) = Hmac::<Sha256>::new_from_slice(secret) else {
        return false;
    };
    mac.update(body);
    mac.verify_slice(&provided).is_ok()
}

#[cfg(test)]
#[path = "webhook_tests.rs"]
mod tests;
