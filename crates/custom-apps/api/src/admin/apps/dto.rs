//! Request/response DTOs for the customer-apps admin endpoints.
//!
//! Serde types shared by `handlers.rs`; the internal helpers that build and
//! consume them live in `ops.rs`.

use axum::Json;
use axum::http::StatusCode;
use entity::apps;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::custom_apps_source::SourceSpec;
use oxy_custom_apps::build_checks::settings::{self as checks_settings, SettingsDto};
use oxy_custom_apps::promotion::OverrideRequest;
use oxy_custom_apps_runtime::function_pauses::FunctionPauses;

use oxy_shared::utils::custom_app_url::build_pretty_url;

/// Standard JSON error body for 4xx/5xx responses. The frontend reads
/// `err.response.data.message` for actionable messaging in the create
/// dialog, so every fail path here surfaces a `message` field rather
/// than relying on the status code alone.
#[derive(Serialize, Debug)]
pub struct ErrorBody {
    pub message: String,
    /// A stable code a console can branch on, where a route defines one
    /// (`functions_access`'s `reason_required`, …). Absent otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<&'static str>,
}

/// Tuple form axum recognises as a response: `(StatusCode, Json<body>)`.
/// Use this for all 4xx returns from the apps admin handlers.
pub type ApiErr = (StatusCode, Json<ErrorBody>);

#[derive(Deserialize, Debug)]
pub struct CreateAppRequest {
    pub name: String,
    /// Owning org. The admin UI's org picker resolves the org by name and
    /// supplies the uuid directly — no slug lookup required.
    pub org_id: Uuid,
    pub project_id: Uuid,
    #[serde(default = "default_branch")]
    pub branch: String,
    /// Optional URL slug override. If absent, derived from `name` and
    /// de-duplicated within the org by appending `-2`, `-3`, … on collision.
    /// Must match the same shape as auto-derived slugs when provided.
    #[serde(default)]
    pub slug: Option<String>,
    /// Where the app's bundle comes from. `s3` is the only source, so
    /// clients may omit the field; a request naming a removed source
    /// (`v0`, `local`) fails to deserialize.
    #[serde(default = "default_source")]
    pub source: SourceSpec,
    /// When true, open a PR on `OXY_CUSTOMER_APPS_REPO` scaffolding the
    /// apps/<org>/<slug>/ folder before returning. PR URL ends up on
    /// `bootstrap_pr_url`.
    #[serde(default)]
    pub scaffold_pr: bool,
    /// Curated template id for the scaffold PR. Defaults to `"vite"` when
    /// absent (back-compat). Validated against the registry; unknown
    /// ids return 400 before any row is inserted.
    #[serde(default)]
    pub template_id: Option<String>,
    /// Stable bundle identifier — the `<repo-org>/<repo-slug>` path
    /// under the customer-apps git repo where this bundle's source
    /// lives. Drives the S3 key
    /// (`customer-apps/<repo_path>/{draft,published}/...`) so the
    /// bundle has the same storage path across every environment.
    ///
    /// Defaults to `<org_slug>/<slug>` when absent — covers the common case where the operator's
    /// admin-row identity matches the repo layout. Operators with
    /// per-env slug drift type this field explicitly so dev and prod
    /// stay aligned.
    #[serde(default)]
    pub repo_path: Option<String>,
}

fn default_source() -> SourceSpec {
    SourceSpec::S3
}

fn default_branch() -> String {
    "main".to_string()
}

/// `POST /{id}/publish` and `/{id}/rollback`: the app, plus — only when the
/// build that just went live carried a staging semantic pin — which views and
/// topics differ between that pin and the revision live reads. Flattened, so
/// a caller that reads an `AppResponse` still does.
#[derive(Serialize, Clone, Debug)]
pub struct PromoteResponse {
    #[serde(flatten)]
    pub app: AppResponse,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub semantic_pin: Option<crate::custom_apps_staging_pin::SemanticPinNotice>,
    /// What a rollback broke: the event listeners it leaves without the event
    /// or schema they were written for. Absent when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

#[derive(Serialize, Clone, Debug)]
pub struct AppResponse {
    pub id: Uuid,
    pub slug: String,
    pub name: String,
    pub org_id: Uuid,
    /// Denormalised on the response so the frontend doesn't have to parse
    /// the URL to build a sync path. Source of truth is the orgs table.
    pub org_slug: String,
    pub project_id: Uuid,
    pub branch: String,
    pub source_repo: String,
    pub status: String,
    /// Canonical pretty URL `<base>/customer-apps/<org_slug>/<app_slug>/`.
    /// Always set; works for every source_type.
    pub url: String,
    /// Subdomain URL, e.g.
    /// `https://mars--command-center.customer-apps-dev.oxygen-hq.com/`.
    ///
    /// There is **no** env var for this. The zone is auto-derived from
    /// `OXY_API_URL` by `HostsConfig::custom_apps_zone`,
    /// mapping the admin host's `app{-env}` first label to
    /// `customer-apps{-env}`. `None` when `OXY_API_URL` is unset/malformed,
    /// the admin host has no `.` (e.g. `localhost`), or its first label
    /// doesn't start with `app` (custom-branded host).
    ///
    /// The admin UI shows the subdomain row only when this is set.
    pub url_subdomain: Option<String>,
    /// Absolute URL of this app's staging environment, e.g.
    /// `https://staging--acme--store.customer-apps.oxygen-hq.com/` — the
    /// unpromoted (draft) build, served with writes held or isolated (see
    /// `internal-docs/customer-apps-functions.md` "## Staging").
    ///
    /// `None` when there is nothing distinct to open there: no staging build
    /// at all, the staging build is the same one already live in production
    /// (nothing to preview), or the zone can't be derived (unset/malformed
    /// `OXY_API_URL`, e.g. local dev).
    ///
    /// Detail-response only (`get_app`) — filled from one extra
    /// `app_environments` read already paid for by that handler.
    /// `list_apps` leaves this `None` rather than add a query per row; see
    /// [`staging_url_for`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub staging_url: Option<String>,
    pub source_type: String,
    pub source_config: serde_json::Value,
    /// Set after a successful PR scaffold; null otherwise.
    pub bootstrap_pr_url: Option<String>,
    pub last_synced_at: Option<String>,
    /// Set by `POST /api/admin/apps/{id}/publish`. NULL = draft.
    /// Customers (non-app-admins) only see / can reach an app when this
    /// is set; app admins always see.
    pub published_at: Option<String>,
    /// Stable bundle identifier in the customer-apps git repo
    /// (`<repo-org>/<repo-slug>`). Drives the S3 key. Defaults to the
    /// row's `<org_slug>/<slug>` when not explicitly overridden; NULL only
    /// on rows from a removed source kind.
    pub repo_path: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    /// This app's newest production view (`usage_reads::last_views`, from the
    /// workspace's usage store), or `None` when nobody has opened the app yet. Drives the list-level
    /// "last active" column on the Custom apps admin page so operators
    /// can sort by "stale apps". Populated by `list_apps` via a single
    /// batched query — `from_model_with_org` leaves it `None` because
    /// per-row queries would be N+1 on the list page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_active_at: Option<String>,
    /// Email of whoever last promoted a build for this app (published /
    /// made-live / rolled back). Resolved by `list_apps` in one batched
    /// query; `None` on the cheap single responses (the detail view reads
    /// richer per-build attribution from `/builds`). Drives the list's
    /// "promoted by" line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_promoted_by_email: Option<String>,
    /// When that last promotion happened. Taken straight from the model
    /// column on every response, so the UI can show "promoted 2d ago".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_promoted_at: Option<String>,
    /// Manifest-derived app glyph URL (`<url><manifest.icon>`), or `None` when
    /// the app declares no `icon`. Same source + shape the homepage launcher
    /// uses (there is no favicon.ico probe); the frontend renders it with a
    /// monogram fallback via `AppMark`. Populated by the list/get handlers via
    /// the shared resolver. See the `oxy-app-visual-identity` skill.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon_url: Option<String>,
    /// Manifest-derived preview-image URL (`<url><manifest.art>`), or `None`.
    /// Rendered with a letter-tile fallback via `AppArt`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub art_url: Option<String>,
    /// True when the build this app is currently serving records no usable
    /// git source (missing repo **or** missing commit — either one alone
    /// can't get you to the code). Drives the "source not recorded" warning
    /// in the admin list, which is how an operator spots an app nobody can
    /// maintain *before* the person who wrote it moves on.
    ///
    /// Populated by `list_apps` via one batched query; left `false` on the
    /// cheap single responses. `false` on an app with no build at all —
    /// nothing is deployed, so nothing is orphaned yet.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub source_unrecorded: bool,
    /// Who put the live (published) build there: `"ci"` for trusted-publishing
    /// CI (GitHub OIDC — `oxyc init-ci --promote`), `"person"` for a user. A CI
    /// job holding a long-lived publish token is `"person"` too: that token
    /// records the human who minted it, and it is not the path the
    /// availability guidelines ask for. `None` when nothing is live, or the
    /// live build names no publisher (it predates the column).
    ///
    /// Drives the list's "Not from CI" badge — an app off the CI path is one
    /// nobody republishes when a platform change requires it. Populated by
    /// `list_apps` via one batched query; `None` on the cheap single responses.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live_published_via: Option<String>,
    /// Is this app OK: `AppHealth`'s values (`down`, `degraded`, `not_measured`,
    /// `quiet`, `operational`) plus `draft`, from the same evaluator as
    /// `/customer-apps/fleet-health` (see [`super::verdict`]). Additive — every
    /// other field is unchanged.
    ///
    /// Populated on the `/customer-apps` list only; `None` on the cheap single
    /// responses, which a consumer reads as "not asked", never as healthy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verdict: Option<oxy_custom_apps::verdicts::ListVerdict>,
    /// The app's availability reading, built by
    /// [`super::list_availability`]. Additive.
    ///
    /// Present only for a published app the evaluator measured. Absent means
    /// "not read here" — a draft, capture off, or the store did not answer — and
    /// a consumer says nothing; it is never
    /// `healthy`. `no_opinion` inside it is a measured "not enough traffic".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub availability: Option<crate::availability::AvailabilityReading>,
    /// The four-eyes rule: production refuses a promote by the identity that
    /// published the build (`custom_apps_promote::second_person`). Set by `PUT
    /// /customer-apps/{id}/promotion-rule`; on every response.
    pub require_second_person_to_promote: bool,
    /// The promote checks gate for this app: `enabled` is the org's
    /// `promote_checks_gate` flag, the rest what the app asks of it
    /// (`custom_apps_build_checks::settings`). Set by `PUT
    /// /customer-apps/{id}/promotion-checks`; on every response.
    pub promotion_checks: SettingsDto,
    /// The effective app-level pause of its functions: the switch, unless its
    /// note has expired. Set by `PUT /customer-apps/{id}/functions-access`; on
    /// every response.
    pub functions_paused: bool,
    /// How many per-function pauses still hold (`apps.function_pauses`).
    pub paused_functions: usize,
}

impl AppResponse {
    pub(super) fn from_model_with_org(m: apps::Model, org_slug: &str) -> Self {
        let url = build_pretty_url(org_slug, &m.slug);
        let promotion_checks = checks_settings::Settings::of(&m).dto(checks_settings::enabled_for(
            oxy_feature_flags::port(),
            m.org_id,
        ));
        let (now, pauses) = (
            chrono::Utc::now(),
            FunctionPauses::from_json(&m.function_pauses),
        );
        let functions_paused = pauses.app_paused(m.functions_paused, now);
        let paused_functions = pauses.live_function_count(now);
        // `subdomain_url_for` returns None when the cluster's admin host
        // doesn't fit the auto-derivation convention (local dev /
        // custom-branded host), which is the only case where the row
        // should be hidden.
        let url_subdomain =
            oxy_host_dispatch::custom_apps_host_dispatch::subdomain_url_for(org_slug, &m.slug);
        Self {
            id: m.id,
            slug: m.slug,
            name: m.name,
            org_id: m.org_id,
            org_slug: org_slug.to_string(),
            project_id: m.project_id,
            branch: m.branch,
            source_repo: m.source_repo,
            status: m.status,
            url,
            url_subdomain,
            // Needs an `app_environments` read the cheap constructor doesn't
            // have; filled by `get_app` via `staging_url_for`.
            staging_url: None,
            source_type: m.source_type,
            source_config: m.source_config,
            bootstrap_pr_url: m.bootstrap_pr_url,
            last_synced_at: m.last_synced_at.map(|d| d.to_rfc3339()),
            published_at: m.published_at.map(|d| d.to_rfc3339()),
            repo_path: m.repo_path,
            created_at: m.created_at.to_rfc3339(),
            updated_at: m.updated_at.to_rfc3339(),
            last_active_at: None,
            last_promoted_by_email: None,
            last_promoted_at: m.last_promoted_at.map(|d| d.to_rfc3339()),
            // Manifest-derived; left None on the cheap constructor and filled by
            // the list/get handlers (which have `db`) via the batched resolver
            // (`icon_art_by_app` / `resolve_manifests_batch`).
            icon_url: None,
            art_url: None,
            source_unrecorded: false,
            live_published_via: None,
            verdict: None,
            availability: None,
            require_second_person_to_promote: m.require_second_person_to_promote,
            promotion_checks,
            functions_paused,
            paused_functions,
        }
    }
}

/// [`AppResponse::staging_url`]'s value: `None` unless the staging
/// environment has a build that differs from what production currently
/// serves (nothing to preview otherwise), in which case it's
/// `environment_url_for(Staging, ..)` — itself `None` when the zone can't be
/// derived (e.g. local dev; see `custom_apps_host_dispatch`).
pub(super) fn staging_url_for(
    org_slug: &str,
    app_slug: &str,
    builds: &crate::custom_apps_env_resolve::EnvironmentBuilds,
) -> Option<String> {
    let staging_build = builds.staging?;
    if Some(staging_build) == builds.production {
        return None;
    }
    oxy_host_dispatch::custom_apps_host_dispatch::environment_url_for(
        &oxy_surface_core::custom_app_environment::AppEnvironment::Staging,
        org_slug,
        app_slug,
    )
}

#[derive(Serialize)]
pub struct BuildConfigResponse {
    pub project_id: Uuid,
    pub branch: String,
    /// Org slug the app is registered under. Echoed back so the
    /// customer-apps `just build` recipe can construct the exact
    /// `OXY_APP_BASE_PATH=/customer-apps/<org>/<slug>/` value without
    /// having to ask the operator — the org might differ from the
    /// folder name (a bundle in `apps/pokehouse/franchise-report/`
    /// can be linked under `test` for local smoke-testing, and the
    /// build still needs to bake the linked org).
    pub org_slug: String,
    /// App slug as registered. Mirrors the URL slug exactly; useful
    /// for the same OXY_APP_BASE_PATH derivation and as a sanity
    /// check against the bundle's own oxy-app.json.
    pub app_slug: String,
}

#[derive(Serialize)]
pub struct OrgForProjectResponse {
    pub project_id: Uuid,
    pub org_slug: String,
}

#[derive(Deserialize, Debug, Default)]
pub struct ListAppsQuery {
    #[serde(default = "default_limit")]
    pub limit: u64,
    #[serde(default)]
    pub offset: u64,
    /// Only this app: the console's refresh of the one row it shows, which
    /// carries the app's current `verdict` and `availability` without walking the
    /// registry. The caller's org scope still applies, so an app outside it is
    /// absent, not denied.
    #[serde(default)]
    pub id: Option<Uuid>,
    /// Only this org's apps, by slug: the browser's Apps tier for one org, paged by
    /// the server rather than cut out of the whole registry in the browser.
    #[serde(default)]
    pub org: Option<String>,
    /// With `org`, only this app: how a deep link to `/admin/apps/<org>/<slug>`
    /// resolves its app in one request instead of walking the registry for it.
    #[serde(default)]
    pub slug: Option<String>,
    /// Case-insensitive match on the app's name or slug.
    #[serde(default)]
    pub q: Option<String>,
    /// `name` for alphabetical (the column, where type-ahead needs it); otherwise
    /// most recently updated first.
    #[serde(default)]
    pub order: Option<String>,
}

/// Page size for the admin app list. Tuned for "recently active is
/// usually what you want" — 50 covers a working session without
/// requiring scroll for typical org sizes, and keeps the first
/// payload small enough to render quickly even with a few hundred
/// apps in the DB.
fn default_limit() -> u64 {
    50
}

#[derive(Serialize)]
pub struct ListAppsResponse {
    pub items: Vec<AppResponse>,
    /// Offset for the next page. `None` when this response returned
    /// fewer items than `limit` (= we're at the tail). Lets the
    /// frontend's infinite query stop fetching without a separate
    /// `total` round trip.
    pub next_offset: Option<u64>,
    /// How many apps match the query across every page, so a partial list can say
    /// "100 of 4,210" instead of looking complete. Absent on a one-row `?id=` read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total: Option<u64>,
}

/// One org that has apps, for the browser's Organizations tier.
#[derive(Serialize, Debug, PartialEq, sea_orm::FromQueryResult)]
pub struct AppOrgRow {
    pub org_id: Uuid,
    pub org_slug: String,
    pub org_name: String,
    pub app_count: i64,
    /// Of those, how many are published: the fleet summary's "published" figure,
    /// exact without the browser holding every app.
    pub published_count: i64,
}

#[derive(Deserialize, Debug)]
pub struct UpdateAppRequest {
    pub name: Option<String>,
    pub slug: Option<String>,
    pub project_id: Option<Uuid>,
    pub branch: Option<String>,
    pub status: Option<String>,
    /// Set the bundle source. With `s3` the only source, this is how a row
    /// left over from a removed source kind (`v0`, `local`) is moved onto
    /// the build store without delete + recreate.
    pub source: Option<SourceSpec>,
}

/// One row of an app's build history (newest first), with flags marking
/// which build each channel currently points at.
#[derive(Debug, Serialize)]
pub struct BuildSummary {
    /// `app_builds.id` — pass this to rollback.
    pub id: Uuid,
    /// Engineer-facing version string (git sha / CI run id).
    pub build_id: String,
    pub created_at: String,
    pub is_draft: bool,
    pub is_published: bool,
    /// Email of the app-admin who ran the publish. `None` for builds
    /// created before the `published_by` column existed.
    pub published_by_email: Option<String>,
    /// The workflow identity of a trusted-publishing (OIDC) build, which no
    /// user published — `published_by_email` is `None` for it.
    pub published_via: Option<String>,
    /// Git provenance captured by `oxyc publish` (all `None` for legacy /
    /// non-git builds). `source_repo` is the raw remote URL; the frontend
    /// normalizes it to a GitHub link against `commit_sha`.
    pub source_repo: Option<String>,
    pub commit_sha: Option<String>,
    pub source_branch: Option<String>,
    /// Bundle validation: `passed` | `pending` | `failed`. Production refuses a
    /// build that has not passed (`validation_not_passed`), so the ledger a
    /// rollback chooses from says which builds it may choose.
    pub validation_status: String,
    /// Why validation failed, when it did.
    pub validation_detail: Option<String>,
    /// The environment the publish moved first: `staging` for a channel publish,
    /// `dev-<handle>` for one to a sandbox. `None` for builds older than the column.
    pub published_to: Option<String>,
}

/// `GET /{id}/builds` response: the build history plus who last promoted a
/// build to live (distinct from each build's original publisher).
#[derive(Debug, Serialize)]
pub struct BuildHistoryResponse {
    pub builds: Vec<BuildSummary>,
    pub promoted_by_email: Option<String>,
    pub promoted_at: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct RollbackRequest {
    /// `app_builds.id` (from `GET .../builds`) to make live.
    pub build_id: Uuid,
    /// Make it live past the promote checks gate, with a reason
    /// (`custom_apps_promote::checks_override`). Only a build production
    /// never served is held; ignored where the org's gate is off.
    #[serde(default)]
    pub override_checks: Option<OverrideRequest>,
}

/// `POST /{id}/publish`'s optional body. The route has always taken none, so
/// no body, an empty one and `null` all ask nothing.
#[derive(Debug, Default, Deserialize)]
pub struct MakeLiveRequest {
    /// Make the draft live past the promote checks gate, with a reason.
    #[serde(default)]
    pub override_checks: Option<OverrideRequest>,
}

impl MakeLiveRequest {
    /// The request a body carries; `Err` is the sentence of a `400`.
    pub fn of(body: &[u8]) -> Result<Self, String> {
        let wrong = |why: String| {
            format!(
                "the body is not JSON of the shape {{\"override_checks\": {{\"reason\": \"...\"}}}}: \
                 {why}"
            )
        };
        if body.iter().all(u8::is_ascii_whitespace) {
            return Ok(Self::default());
        }
        match serde_json::from_slice(body).map_err(|e| wrong(e.to_string()))? {
            serde_json::Value::Null => Ok(Self::default()),
            object @ serde_json::Value::Object(_) => {
                serde_json::from_value(object).map_err(|e| wrong(e.to_string()))
            }
            _ => Err(wrong("it is not an object".to_string())),
        }
    }
}

/// Request body for every batch endpoint: the app ids to act on.
#[derive(Debug, Deserialize)]
pub struct BatchIdsRequest {
    pub ids: Vec<Uuid>,
    /// Batch publish and promote latest only: move each app past the promote
    /// checks gate, with one reason. Decided and audited per app; an app
    /// whose caller may not is that app's failed row.
    #[serde(default)]
    pub override_checks: Option<OverrideRequest>,
}

/// One app's outcome in a batch response. `ok = false` carries a short reason
/// (e.g. "App not found.") so the UI can name which apps failed.
#[derive(Debug, Serialize)]
pub struct BatchItemResult {
    pub id: Uuid,
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The machine-readable code of a failure that has one:
    /// `draft_published_by_agent` (a promote of a build a sandbox agent token
    /// published), `staging_never_served` (a build staging never served — a
    /// sandbox's, under *promote latest*) or `migration_failed`. Absent, not
    /// `null`, on every other row.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<&'static str>,
}

impl BatchItemResult {
    pub(super) fn ok(id: Uuid) -> Self {
        Self {
            id,
            ok: true,
            error: None,
            code: None,
        }
    }

    pub(super) fn failed(id: Uuid, message: String) -> Self {
        Self {
            id,
            ok: false,
            error: Some(message),
            code: None,
        }
    }

    /// [`Self::failed`] for an app operation's failure: its sentence, and its
    /// code when it has one.
    pub(super) fn refused(id: Uuid, failure: oxy_surface_core::app_lifecycle::AppOpError) -> Self {
        Self {
            code: failure.code(),
            ..Self::failed(id, failure.message)
        }
    }
}

/// Aggregate result of a batch mutation. The request is 200 whenever it is
/// well-formed — individual failures live in `results`, not the status code —
/// so the UI can report "published 4, 1 failed" from a single response.
#[derive(Debug, Serialize)]
pub struct BatchResponse {
    pub succeeded: usize,
    pub failed: usize,
    pub results: Vec<BatchItemResult>,
}

impl BatchResponse {
    pub(super) fn from_results(results: Vec<BatchItemResult>) -> Self {
        let succeeded = results.iter().filter(|r| r.ok).count();
        Self {
            failed: results.len() - succeeded,
            succeeded,
            results,
        }
    }
}

#[cfg(test)]
#[path = "dto_tests.rs"]
mod tests;
