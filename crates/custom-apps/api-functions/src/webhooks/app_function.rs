//! Custom-app webhook receiver — an unauthenticated POST from a third party,
//! verified by the platform, dispatched to an Oxy Function.
//!
//! ## Why the platform verifies, not the function
//!
//! A function *could*: `x-*` headers reach app code, and `req.body` is the raw
//! request bytes (`String::from_utf8_lossy`, no parse/re-serialize), so an HMAC
//! computed in JS would match. But then an unverified request has already
//! reached app code, and a forgotten check is silent. Verifying here means it
//! cannot be forgotten — the same call `oxy_api_world_model::toast_webhook` makes.
//!
//! ## Fail closed, twice
//!
//! No `webhook:` block in the manifest → **404**, as if the endpoint did not
//! exist. No resolvable secret → **401**. The first distinction matters because
//! this route is anonymous: answering "wrong signature" for an undeclared
//! function would turn it into a directory of every function an app has.
//!
//! ## Why it enqueues rather than runs
//!
//! Providers retry on non-2xx — Uber ~7 times with exponential backoff — so the
//! answer has to be fast and must not depend on the work succeeding. The job is
//! durable (queued through the `FunctionRuns` port), so it survives instance death and inherits
//! the queue's retry, and the caller gets `202` as soon as the sender is proven.
//!
//! ## What the function can and cannot do
//!
//! It runs the SYSTEM path: no invoking user, so no workspace role, so an
//! `airhouse_managed` credential is minted **Reader** (see
//! `oxy_custom_apps_host::host::factory::should_resolve_role`). A webhook function therefore
//! cannot write airhouse — but it CAN write `ctx.storage`, which is app-scoped
//! and consults no role. Land the payload there and let an Automation, which
//! does resolve a role, do the warehouse write.

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;

use std::sync::Arc;

use super::strikes;
use crate::custom_apps_functions::function_webhook_contract;
use oxy_custom_apps_runtime::function_runs::FunctionRuns;
use oxy_custom_apps_runtime::function_trigger::{Asked, FunctionJobTrigger, WebhookContract};
use oxy_surface_core::custom_app_environment::AppEnvironment;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter};

type HmacSha256 = Hmac<Sha256>;

/// The one answer to every "does this endpoint exist" question.
pub(super) fn no_such_webhook() -> (StatusCode, String) {
    (StatusCode::NOT_FOUND, "no such webhook".to_string())
}

/// The answer to a declared secret that resolves to nothing usable.
pub(super) fn secret_not_configured() -> (StatusCode, String) {
    (
        StatusCode::UNAUTHORIZED,
        "webhook signing secret is not configured".to_string(),
    )
}

/// `POST /api/webhooks/apps/{org_slug}/{app_slug}/{function_name}`
///
/// A sender that keeps failing to deliver to this endpoint is refused before
/// anything is read (`webhooks::strikes`).
#[tracing::instrument(skip_all, fields(org = %org_slug, app = %app_slug, function = %function_name))]
pub async fn app_function_webhook(
    State(runs): State<Arc<dyn FunctionRuns>>,
    Path((org_slug, app_slug, function_name)): Path<(String, String, String)>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let key = strikes::key(&headers, &[&org_slug, &app_slug, &function_name]);
    strikes::guard(
        key.as_ref(),
        deliver(
            runs.as_ref(),
            (&org_slug, &app_slug, &function_name),
            &headers,
            &body,
        ),
    )
    .await
}

/// Resolve the endpoint, verify the sender, queue the run.
async fn deliver(
    runs: &dyn FunctionRuns,
    (org_slug, app_slug, function_name): (&str, &str, &str),
    headers: &HeaderMap,
    body: &[u8],
) -> Result<StatusCode, (StatusCode, String)> {
    let db = oxy_platform::db::establish_connection()
        .await
        .map_err(|e| {
            tracing::error!("db connection failed: {e}");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "database unavailable".to_string(),
            )
        })?;

    let (app, contract) = resolve_webhook_target(&db, org_slug, app_slug, function_name).await?;

    // Past this point the endpoint is admitted to exist, so failures are 401 —
    // the caller has proven nothing yet.
    let keys = resolve_signing_keys(&app, &contract.secret_var).await?;
    verify_signature(
        headers,
        body,
        &contract.signature_header,
        &contract.encoding,
        contract.signature_prefix.as_deref(),
        &keys,
    )?;

    enqueue((&db, runs), &app, function_name, body).await
}

/// The signing key(s) a declared `secretVar` resolves to.
///
/// A declared-but-unresolvable secret is the dangerous case — an anonymous route
/// with nothing to verify against — so it is a 401, never an open endpoint. A
/// secret that exists but is blank counts as unresolvable for the same reason:
/// an empty key would otherwise be a *valid* HMAC key that any caller could
/// compute with.
async fn resolve_signing_keys(
    app: &entity::apps::Model,
    secret_var: &str,
) -> Result<String, (StatusCode, String)> {
    resolve_app_secret(app.project_id, app.id, secret_var)
        .await
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| {
            tracing::warn!(
                app = %app.id, secret = %secret_var,
                "rejecting app webhook: declared secret does not resolve",
            );
            secret_not_configured()
        })
}

/// The function's input: the body as JSON, or — not every provider sends
/// JSON — as a string, rather than dropped for failing to parse something
/// nobody promised.
pub(super) fn payload_of(body: &[u8]) -> serde_json::Value {
    serde_json::from_slice::<serde_json::Value>(body)
        .unwrap_or_else(|_| serde_json::Value::String(String::from_utf8_lossy(body).into_owned()))
}

/// Hand the verified body to the function as a durable job and answer at once.
///
/// The enqueue failing is OUR fault, not the sender's, so it is a 5xx — which is
/// also what makes the provider retry, and a retry is exactly the recovery we
/// want for a job we failed to record.
async fn enqueue(
    (db, runs): (&DatabaseConnection, &dyn FunctionRuns),
    app: &entity::apps::Model,
    function_name: &str,
    body: &[u8],
) -> Result<StatusCode, (StatusCode, String)> {
    let payload = payload_of(body);
    // A job runs in production: a provider webhook on this route addresses the
    // live app, and the task names no environment.
    let asked = Asked {
        trigger: FunctionJobTrigger::Webhook,
        environment: &AppEnvironment::Production,
        credential_token_id: None,
    };
    match runs
        .queue(db, (app.id, function_name), Some(payload), asked)
        .await
    {
        Ok(run_id) => {
            tracing::info!(app = %app.id, function = %function_name, run = %run_id, "app webhook accepted");
            Ok(StatusCode::ACCEPTED)
        }
        Err(e) => {
            // Payload-free by construction: `TriggerError::Enqueue` holds only the
            // error's kind (`error_kind`), and every other variant names only the
            // app, function or environment. This module reports to Sentry
            // (`CUSTOM_APPS_MARKER_EXEMPT`), so keep it that way.
            tracing::error!(
                app = %app.id, function = %function_name,
                "app webhook enqueue failed: {e}"
            );
            Err((
                StatusCode::INTERNAL_SERVER_ERROR,
                "could not enqueue the webhook job".to_string(),
            ))
        }
    }
}

/// The app and the webhook contract its published manifest declares.
///
/// Every failure here is the SAME 404. Resolving the org, the app, the published
/// build, the function and its `webhook:` block are all "does this endpoint
/// exist" questions, and to a stranger the honest answer to all of them is no —
/// distinguishing them would make the route a directory of every function an app
/// has, and of which apps exist at all.
async fn resolve_webhook_target(
    db: &DatabaseConnection,
    org_slug: &str,
    app_slug: &str,
    function_name: &str,
) -> Result<(entity::apps::Model, WebhookContract), (StatusCode, String)> {
    let not_found = no_such_webhook;

    let app = resolve_app(db, org_slug, app_slug)
        .await
        .ok_or_else(not_found)?;
    super::refuse_while_paused(oxy_feature_flags::port(), &app)?;
    let manifest = function_manifest(db, &app, function_name)
        .await
        .ok_or_else(not_found)?;
    let contract = function_webhook_contract(&manifest).ok_or_else(not_found)?;
    super::refuse_while_function_paused(&app, function_name)?;
    Ok((app, contract))
}

/// HMAC-SHA256 over the RAW body, compared against every configured key.
///
/// Comma-separated keys are a rotation pair, not a list of tenants: providers
/// that issue two live signing keys (Uber's `BASIC_HMAC` does) sign with either
/// during a rotation, so accepting only one drops half the events for as long as
/// the overlap lasts.
///
/// The comparison is `Mac::verify_slice`, which is constant-time. A byte-wise
/// `==` on a signature leaks its prefix through timing.
///
/// `signature_prefix` is the provider's fixed lead-in before the digest
/// (GitHub's `sha256=`). When the manifest declares one, the header must
/// carry it and it is stripped before decoding; a header without it is a
/// 401, not a guess at where the digest starts. When none is declared the
/// whole value is the digest, as before.
pub(super) fn verify_signature(
    headers: &HeaderMap,
    body: &[u8],
    signature_header: &str,
    encoding: &str,
    signature_prefix: Option<&str>,
    keys: &str,
) -> Result<(), (StatusCode, String)> {
    let provided = headers
        .get(signature_header)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .ok_or((
            StatusCode::UNAUTHORIZED,
            format!("missing `{signature_header}` header"),
        ))?;
    let provided = match signature_prefix {
        Some(prefix) => provided.strip_prefix(prefix).ok_or((
            StatusCode::UNAUTHORIZED,
            format!("signature does not start with `{prefix}`"),
        ))?,
        None => provided,
    };

    let provided_bytes = match encoding {
        // Uber sends LOWERCASE hex; accept either case rather than reject a
        // provider for shouting.
        "hex" => hex::decode(provided.to_ascii_lowercase())
            .map_err(|_| (StatusCode::UNAUTHORIZED, "signature is not hex".to_string()))?,
        "base64" => BASE64.decode(provided).map_err(|_| {
            (
                StatusCode::UNAUTHORIZED,
                "signature is not base64".to_string(),
            )
        })?,
        other => {
            return Err((
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("unknown webhook signature encoding '{other}'"),
            ));
        }
    };

    for key in keys.split(',').map(str::trim).filter(|k| !k.is_empty()) {
        let mut mac = match HmacSha256::new_from_slice(key.as_bytes()) {
            Ok(m) => m,
            Err(_) => continue,
        };
        mac.update(body);
        if mac.verify_slice(&provided_bytes).is_ok() {
            return Ok(());
        }
    }
    Err((StatusCode::UNAUTHORIZED, "signature mismatch".to_string()))
}

/// The app behind `(org_slug, app_slug)`, or `None`.
pub(crate) async fn resolve_app(
    db: &DatabaseConnection,
    org_slug: &str,
    app_slug: &str,
) -> Option<entity::apps::Model> {
    let org = entity::organizations::Entity::find()
        .filter(entity::organizations::Column::Slug.eq(org_slug))
        .one(db)
        .await
        .ok()??;
    entity::apps::Entity::find()
        .filter(entity::apps::Column::OrgId.eq(org.id))
        .filter(entity::apps::Column::Slug.eq(app_slug))
        .one(db)
        .await
        .ok()?
}

/// A function's `manifest_json` from the build **production** serves.
///
/// Production only — never staging, and no fallback to it. A staging build is
/// unreviewed by definition, and this route is reachable by anyone on the
/// internet: letting it declare a webhook would make "promote" stop being the
/// thing that decides what the world can reach. Staging and sandboxes have a
/// route of their own, verified with their own secret and running under
/// their own policy (`webhooks::app_function_env`).
async fn function_manifest(
    db: &DatabaseConnection,
    app: &entity::apps::Model,
    function_name: &str,
) -> Option<serde_json::Value> {
    let build_id = oxy_custom_apps::env_resolve::resolve_environment(
        db,
        app,
        &oxy_surface_core::custom_app_environment::AppEnvironment::Production,
    )
    .await
    .ok()?
    .build_id?;
    entity::app_functions::Entity::find()
        .filter(entity::app_functions::Column::BuildId.eq(build_id))
        .filter(entity::app_functions::Column::Name.eq(function_name))
        .one(db)
        .await
        .ok()?
        .and_then(|f| f.manifest_json)
}

/// One app-scoped secret, by the bare key a manifest names.
///
/// Same namespace `ctx.env` reads (`apps/<app_id>/<KEY>`), so an author sets the
/// signing key exactly as they set every other app secret, and a manifest cannot
/// reach the project's secrets or another app's.
async fn resolve_app_secret(
    project_id: uuid::Uuid,
    app_id: uuid::Uuid,
    key: &str,
) -> Option<String> {
    use oxy_platform::secrets::secret_manager::SecretManagerService;
    SecretManagerService::new(project_id)
        .get_secret(&format!("apps/{app_id}/{key}"))
        .await
}

#[cfg(test)]
mod tests {
    use super::{HmacSha256, verify_signature};
    use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD as BASE64;
    use hmac::{KeyInit, Mac};

    const HEADER: &str = "x-uber-signature";

    /// The digest a provider would send: HMAC-SHA256 over the raw body.
    fn digest(key: &str, body: &[u8]) -> Vec<u8> {
        let mut mac = HmacSha256::new_from_slice(key.as_bytes()).unwrap();
        mac.update(body);
        mac.finalize().into_bytes().to_vec()
    }

    fn signed_hex(key: &str, body: &[u8]) -> String {
        hex::encode(digest(key, body))
    }

    fn headers(value: &str) -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert(
            HeaderName::from_static(HEADER),
            HeaderValue::from_str(value).unwrap(),
        );
        h
    }

    fn status(r: Result<(), (StatusCode, String)>) -> StatusCode {
        r.expect_err("expected a rejection").0
    }

    #[test]
    fn accepts_a_correct_hex_signature() {
        let body = br#"{"event":"eats.report.success"}"#;
        let h = headers(&signed_hex("k1", body));
        assert!(verify_signature(&h, body, HEADER, "hex", None, "k1").is_ok());
    }

    /// The rotation case this whole comma-separated shape exists for: a provider
    /// mid-rotation signs with EITHER live key, so a receiver that accepts only
    /// the first drops half the events for the length of the overlap.
    #[test]
    fn accepts_either_key_of_a_rotation_pair() {
        let body = b"payload";
        for key in ["old-key", "new-key"] {
            let h = headers(&signed_hex(key, body));
            assert!(
                verify_signature(&h, body, HEADER, "hex", None, "old-key, new-key").is_ok(),
                "rotation pair rejected a signature made with {key}"
            );
        }
    }

    #[test]
    fn rejects_a_key_outside_the_rotation_pair() {
        let body = b"payload";
        let h = headers(&signed_hex("retired-key", body));
        assert_eq!(
            status(verify_signature(
                &h,
                body,
                HEADER,
                "hex",
                None,
                "old-key,new-key"
            )),
            StatusCode::UNAUTHORIZED
        );
    }

    /// The forgery case: right key, but the body was altered in flight. The MAC
    /// is over the RAW bytes, so any mutation must fail — this is what stops a
    /// replayed-envelope-with-swapped-payload attack.
    #[test]
    fn rejects_a_tampered_body() {
        let signed = b"{\"amount\":1}";
        let h = headers(&signed_hex("k1", signed));
        let tampered = b"{\"amount\":9}";
        assert_eq!(
            status(verify_signature(&h, tampered, HEADER, "hex", None, "k1")),
            StatusCode::UNAUTHORIZED
        );
    }

    /// A truncated signature must NOT pass on its matching prefix. `verify_slice`
    /// compares length first; a hand-rolled `starts_with` would accept this and
    /// reduce the forgery cost to brute-forcing one byte.
    #[test]
    fn rejects_a_truncated_signature() {
        let body = b"payload";
        let full = signed_hex("k1", body);
        let h = headers(&full[..8]);
        assert_eq!(
            status(verify_signature(&h, body, HEADER, "hex", None, "k1")),
            StatusCode::UNAUTHORIZED
        );
    }

    /// GitHub's `x-hub-signature-256: sha256=<hex>`. The prefix is declared,
    /// so it is stripped — and only it: a declared prefix the header lacks is
    /// a 401 of its own, and an undeclared one is still "not hex", which is
    /// what a GitHub delivery got before the manifest could say so.
    #[test]
    fn strips_a_declared_signature_prefix() {
        let body = b"{\"action\":\"opened\"}";
        let h = headers(&format!("sha256={}", signed_hex("k1", body)));
        assert!(verify_signature(&h, body, HEADER, "hex", Some("sha256="), "k1").is_ok());

        let bare = headers(&signed_hex("k1", body));
        let err = verify_signature(&bare, body, HEADER, "hex", Some("sha256="), "k1")
            .expect_err("a declared prefix the header lacks must not verify");
        assert_eq!(err.0, StatusCode::UNAUTHORIZED);
        assert_eq!(err.1, "signature does not start with `sha256=`");

        let err = verify_signature(&h, body, HEADER, "hex", None, "k1")
            .expect_err("a prefixed digest with no declared prefix is not hex");
        assert_eq!(err.0, StatusCode::UNAUTHORIZED);
        assert_eq!(err.1, "signature is not hex");
    }

    #[test]
    fn accepts_uppercase_hex() {
        let body = b"payload";
        let h = headers(&signed_hex("k1", body).to_ascii_uppercase());
        assert!(verify_signature(&h, body, HEADER, "hex", None, "k1").is_ok());
    }

    #[test]
    fn accepts_base64_when_the_manifest_says_so() {
        let body = b"payload";
        let h = headers(&BASE64.encode(digest("k1", body)));
        assert!(verify_signature(&h, body, HEADER, "base64", None, "k1").is_ok());
    }

    /// Encoding is not sniffed: a base64 digest presented to a `hex` contract is
    /// a mismatch, not a lucky parse.
    #[test]
    fn does_not_sniff_the_encoding() {
        let body = b"payload";
        let h = headers(&BASE64.encode(digest("k1", body)));
        assert_eq!(
            status(verify_signature(&h, body, HEADER, "hex", None, "k1")),
            StatusCode::UNAUTHORIZED
        );
    }

    #[test]
    fn rejects_a_missing_signature_header() {
        assert_eq!(
            status(verify_signature(
                &HeaderMap::new(),
                b"payload",
                HEADER,
                "hex",
                None,
                "k1"
            )),
            StatusCode::UNAUTHORIZED
        );
    }

    #[test]
    fn rejects_an_undecodable_signature() {
        let h = headers("not-a-digest");
        assert_eq!(
            status(verify_signature(&h, b"payload", HEADER, "hex", None, "k1")),
            StatusCode::UNAUTHORIZED
        );
    }

    /// A signature is trimmed, not rejected, for the whitespace a proxy adds.
    #[test]
    fn tolerates_surrounding_whitespace() {
        let body = b"payload";
        let h = headers(&format!("  {}  ", signed_hex("k1", body)));
        assert!(verify_signature(&h, body, HEADER, "hex", None, "k1").is_ok());
    }

    /// A secret of only separators leaves nothing to verify against, so it must
    /// reject rather than fall out of the loop as success.
    #[test]
    fn rejects_when_the_secret_holds_no_usable_key() {
        let body = b"payload";
        let h = headers(&signed_hex("k1", body));
        assert_eq!(
            status(verify_signature(&h, body, HEADER, "hex", None, " , ,")),
            StatusCode::UNAUTHORIZED
        );
    }

    /// An unknown encoding is OUR misconfiguration, not the caller's failure to
    /// authenticate — answering 401 would send a provider into a retry loop over
    /// a manifest typo it can do nothing about.
    /// ⚠️ CROSS-REPO CONTRACT — an external uptime monitor asserts on this exact
    /// body, so it is not free text.
    ///
    /// `allquiet/uptime/monitors.tf` in oxy-hq/infrastructure probes a real
    /// custom app by POSTing a DELIBERATELY WRONG signature and asserting
    /// `401` + this string. That is the whole design: reaching "signature
    /// mismatch" means the request got past `resolve_webhook_target` (so
    /// Postgres answered org → app → published build → the declared webhook)
    /// and past `resolve_signing_keys` (so the secret manager read a non-empty
    /// key), then actually ran the HMAC. It proves more resolution than a 202
    /// does, and — the point — it needs no valid signature, so no signing
    /// material has to live in a monitoring vendor, in SSM, or in a
    /// `TF_VAR_*`, and rotating the app's secret cannot break the probe.
    ///
    /// The other 401 bodies are what make it specific: "webhook signing secret
    /// is not configured" means the secret vanished, and "signature is not hex"
    /// means the monitor's header is malformed. Both are real failures the
    /// monitor should catch, and it only catches them because this string is
    /// distinct from them. Changing any of these three words changes what that
    /// monitor means; change them together.
    #[test]
    fn a_wrong_signature_reports_mismatch_verbatim() {
        let body = b"payload";
        // Valid lowercase hex, 32 bytes — the right SHAPE, the wrong value. A
        // malformed header would stop earlier at "signature is not hex" and the
        // monitor would be asserting the wrong thing entirely.
        let wrong = "0".repeat(64);
        let err = verify_signature(&headers(&wrong), body, HEADER, "hex", None, "the-real-key")
            .expect_err("a zero signature must not verify");

        assert_eq!(err.0, StatusCode::UNAUTHORIZED);
        assert_eq!(
            err.1, "signature mismatch",
            "an external monitor asserts this string; see the doc comment above"
        );
    }

    #[test]
    fn an_unknown_encoding_is_a_server_error_not_a_401() {
        let body = b"payload";
        let h = headers(&signed_hex("k1", body));
        assert_eq!(
            status(verify_signature(&h, body, HEADER, "base32", None, "k1")),
            StatusCode::INTERNAL_SERVER_ERROR
        );
    }
}

/// This module sits under the `custom_apps` marker only through its crate's
/// name, and is exempt from the Sentry drop by path
/// (`CUSTOM_APPS_MARKER_EXEMPT`). A move of this file silently drops its lines
/// unless the constant follows; fed the real `module_path!()`, this fails where
/// it does not.
#[cfg(test)]
mod sentry_class_pin {
    use oxy_telemetry::sentry_filter::{Disposition, drop_log, sentry_disposition};
    use tracing::Level;

    #[test]
    fn the_webhook_receiver_keeps_its_sentry_class_at_its_real_path() {
        let child = module_path!();
        let (module, _) = child.rsplit_once("::").expect("a nested module path");
        assert!(module.ends_with("::app_function"), "{module}");
        for path in [module, child] {
            assert_eq!(
                sentry_disposition(path, &Level::ERROR),
                Disposition::Event,
                "{path}"
            );
            assert!(!drop_log(Some(path)), "{path}");
        }
    }
}
