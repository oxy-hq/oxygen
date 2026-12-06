//! What a function's entry in `oxy-app.json` declares, as the host reads it
//! (the subset relevant to invocation). Publish checks the same entry first
//! (`oxy_custom_apps::{function_schema, function_read_plane}`), so a stored
//! build only holds what those checks let through.

use std::time::Duration;

use serde::Deserialize;

#[derive(Debug, Deserialize, Default)]
pub(super) struct FunctionManifestEntry {
    #[serde(default)]
    pub(super) route: Option<bool>,
    #[serde(default, rename = "timeoutSeconds")]
    pub(super) timeout_seconds: Option<u32>,
    #[serde(default, rename = "rateLimitPerMinute")]
    pub(super) rate_limit_per_minute: Option<u64>,
    /// Raise this function's `ctx.fetch` response ceiling above the 10 MiB
    /// default. Opt-in per function rather than a global env var, because the
    /// cap protects a SHARED process: one serve instance hosts many apps, and a
    /// response is read fully into memory and then into a JS string (×1.33 when
    /// base64). One app needing a large document should not raise the ceiling
    /// for every app beside it.
    #[serde(default)]
    pub(super) fetch: Option<FetchSpec>,
    /// Opt-in result caching. Absent → never cached (the safe default for a
    /// side-effectful function). Present with a positive `ttlSeconds` → a route
    /// invocation's result is cached per (build, function, user, body) for that
    /// window. Only declare this for read-only / idempotent functions.
    #[serde(default)]
    pub(super) cache: Option<CacheSpec>,
    /// Databases this function's `ctx.warehouse.*` writes may target. Absent or
    /// empty → the function may NOT write to any database (fail-closed): a write
    /// is rejected before any connector — and therefore any ephemeral credential
    /// — is built. Read-only functions omit it. This is the §11.3 app-scoped
    /// destination allowlist; without it a function could `ctx.warehouse.exec`
    /// arbitrary DDL/DML against the project's source warehouse.
    #[serde(default)]
    pub(super) destinations: Option<Vec<String>>,
    /// Opt-in capability to write app-scoped secrets via `ctx.secrets.set`
    /// (fail-closed: absent → writes rejected). Only the app's own
    /// `apps/<app_id>/` namespace is writable. Declare for functions that
    /// persist state (e.g. a scheduled token-refresher).
    #[serde(default)]
    pub(super) secrets: Option<SecretsSpec>,
    /// Opt-in capability to send email via `ctx.email.send` (fail-closed: absent
    /// → sends rejected). The platform controls the `from` address; the function
    /// may set `replyTo` only. Declare for functions that email end-users.
    #[serde(default)]
    pub(super) email: Option<EmailSpec>,
    /// Opt-in capability for `ctx.notify` — tell people in this org something,
    /// by user, role-at-location or team (fail-closed: absent → every call
    /// rejected). The platform resolves who and how; the function never sees
    /// an address. Each `kind` the function sends is declared here, because a
    /// kind is what a person mutes, and `critical: true` is a kind they cannot.
    #[serde(default)]
    pub(super) notify: Option<NotifySpec>,
    /// Opt-in capability for `ctx.storage` (fail-closed: absent → all storage ops
    /// rejected). `read` permits getDownloadUrl/list/get; `write` permits
    /// getUploadUrl/put. Scoped to the app's own `customer-app-storage/<app_id>/`
    /// silo. Declare for functions that accept uploads or serve stored files.
    #[serde(default)]
    pub(super) storage: Option<StorageSpec>,
    /// Opt-in capability for `ctx.oltp` — read/write the app's OWN per-org OLTP
    /// schema on the managed Postgres tenant, and nothing else (fail-closed:
    /// absent → every `ctx.oltp` call rejected). A pure GATE: the target schema
    /// is `app_<writer>` where the writer is DERIVED from the app's own slug
    /// host-side, never taken from here — so a manifest cannot point `ctx.oltp`
    /// at another app's schema. The resolved role has DML rights on that one
    /// schema, reaching neither another app's data nor the analyst-visible
    /// `raw_*` schemas. The writer must be provisioned first.
    #[serde(default)]
    pub(super) oltp: Option<OltpSpec>,
    /// Opt-in capability for `ctx.airhouse` — the app's own facts in its
    /// workspace's Airhouse (fail-closed: absent → every `ctx.airhouse` call
    /// rejected). A pure GATE like `oltp`: the schema is `app_<writer>`, derived
    /// from the app's slug host-side, so a manifest cannot name another app's.
    #[serde(default)]
    pub(super) airhouse: Option<AirhouseSpec>,
    /// Customer warehouses this function may write to anyway, each mapped to the
    /// reason. Customer warehouses are read-only to apps; a database in
    /// `destinations` that is one is refused unless it is named here too.
    #[serde(default, rename = "customerWarehouseWrites")]
    pub(super) customer_warehouse_writes: Option<std::collections::BTreeMap<String, String>>,
    #[serde(default)]
    pub(super) webhook: Option<WebhookSpec>,
    /// Events this function listens to: a qualified `<app>/<event>` string or an
    /// array of them. A function may also have a `route`, `schedule` or
    /// `webhook`. The strings are validated where the manifest is checked
    /// (`oxy_custom_apps_data::events::catalog::function_subscribes`), not here.
    #[serde(default)]
    pub(super) on: Option<OnSpec>,
    /// Opt-in capability to publish events: `"events": { "publish": [...] }`
    /// names the events from the app's `events` catalogue this function may
    /// publish (fail-closed: absent → publishing rejected).
    #[serde(default)]
    pub(super) events: Option<EventsSpec>,
    /// Opt-in capability for `ctx.org.people()` — the org's people directory
    /// (fail-closed: absent → the call is rejected).
    ///
    /// Exists because an app that models work assigned to humans currently has
    /// no way to name one. A function cannot reach `GET /api/orgs/{org}/members`,
    /// so apps invent their own user ids and hold no human name at all — which
    /// is why one of them drops a "who did this" column rather than guess.
    ///
    /// **Read-only, and deliberately not a contact list.** It answers with
    /// display names and roles — not locations, which the platform does not hold
    /// for a member. It DOES include frontline workers holding a grant on this
    /// app, tagged `kind`, because the directory names whoever can reach the app.
    /// It does not return email addresses or
    /// phone numbers. Naming somebody on a roster is a different need from being
    /// able to message them off-platform, and only the first one is what the
    /// missing capability was blocking. Widening it is a product decision, not a
    /// follow-up.
    #[serde(default)]
    pub(super) org: Option<OrgSpec>,
    /// Opt-in capability for `ctx.platform.facts()` — ids and counts about
    /// every org on the deployment (fail-closed: absent → the call is
    /// rejected). Necessary, not sufficient: the host also requires the app's
    /// org to be one of the deployment's internal orgs (`OXY_INTERNAL_ORGS`),
    /// so declaring it in a customer's app opens nothing. For the internal app
    /// staff read accounts in.
    #[serde(default)]
    pub(super) platform: Option<PlatformSpec>,
    /// Opt-in capability for `ctx.math` — start and read the app's own
    /// decision runs (fail-closed: absent → every call rejected, in every
    /// environment).
    #[serde(default)]
    pub(super) decisions: Option<DecisionsSpec>,
    /// `"oxygen": { … }` — the platform actions this function asks for, which
    /// it calls under `ctx.oxygen` (`"frontline": { "devices": "manage" }`,
    /// `"sourceUploads": { "pipelines": [...] }`). Asks, never grants: an org admin approves it
    /// (`oxy_authn::token::app_access`), and the host refuses the op until
    /// then. Read by `oxy_custom_apps::platform_access`, the one reader the
    /// approval page also uses.
    #[serde(default)]
    pub(super) oxygen: Option<oxy_custom_apps::platform_access::PlatformActionSpecs>,
    /// Retry policy for **background** runs (scheduled or manual job triggers) —
    /// absent → a job run is attempted once. Route invocations are request-scoped
    /// and never retried. Maps to the durable queue's `RetryPolicy` so a transient
    /// failure re-runs the whole isolate with exponential backoff. See the Oxy
    /// Function Jobs design (2026-07-10).
    #[serde(default)]
    pub(super) retries: Option<RetriesSpec>,
    /// `"readOnly": true`: the function promises to only read
    /// (`internal-docs/custom-app-function-read-plane.md`). Publish refuses it
    /// beside a capability that writes or sends
    /// (`oxy_custom_apps::function_read_plane`). Read leniently, like
    /// `reactive`: a value of another type reads as absent.
    #[serde(default, rename = "readOnly", deserialize_with = "lenient")]
    pub(super) read_only: Option<bool>,
    /// `"reactive": { "maxAgeSeconds": N }`: a read-only route function's
    /// result may be reused for up to N seconds ([`Self::reactive_max_age`]).
    #[serde(default, deserialize_with = "lenient")]
    pub(super) reactive: Option<ReactiveSpec>,
}

/// `"reactive": { "maxAgeSeconds": 300 }`. Publish refuses any other key.
#[derive(Debug, Deserialize, Default, Clone)]
pub(super) struct ReactiveSpec {
    #[serde(default, rename = "maxAgeSeconds")]
    pub(super) max_age_seconds: Option<u64>,
}

/// A field whose value has another shape reads as absent instead of failing
/// the whole entry. An entry that fails to parse runs with no capabilities at
/// all (`pipeline`), so a field added after builds were published must never
/// make an old one fail: a build published before publish checked the field
/// may hold anything there.
fn lenient<'de, D, T>(d: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    let value = serde_json::Value::deserialize(d)?;
    Ok(serde_json::from_value(value).ok())
}

/// Manifest retry block for background function jobs. `maxAttempts` counts the
/// first try, so `maxAttempts: 3` = up to 2 retries. Backoff is exponential
/// (doubling) between `minTimeoutMs` and `maxTimeoutMs`.
#[derive(Debug, Deserialize, Default, Clone)]
pub(super) struct RetriesSpec {
    #[serde(rename = "maxAttempts")]
    pub(super) max_attempts: Option<u32>,
    #[serde(rename = "minTimeoutMs")]
    pub(super) min_timeout_ms: Option<u64>,
    #[serde(rename = "maxTimeoutMs")]
    pub(super) max_timeout_ms: Option<u64>,
}

/// Hard cap on retries a manifest can request, so a typo (`maxAttempts: 9999`)
/// can't wedge the queue re-running a persistently-failing function forever.
pub(super) const MAX_JOB_RETRIES: u32 = 10;

#[derive(Debug, Deserialize, Default, Clone)]
pub(super) struct CacheSpec {
    #[serde(rename = "ttlSeconds")]
    pub(super) ttl_seconds: Option<u64>,
}

#[derive(Debug, Deserialize, Default, Clone)]
pub(super) struct FetchSpec {
    #[serde(default, rename = "maxResponseBytes")]
    pub(super) max_response_bytes: Option<u64>,
}

#[derive(Debug, Deserialize, Default, Clone)]
pub(super) struct SecretsSpec {
    #[serde(default)]
    pub(super) write: Option<bool>,
}

#[derive(Debug, Deserialize, Default, Clone)]
pub(super) struct EmailSpec {
    #[serde(default)]
    pub(super) send: Option<bool>,
}

/// `"notify": { "kinds": { "list_overdue": {}, "safety": { "critical": true } } }`.
#[derive(Debug, Deserialize, Default, Clone)]
pub(super) struct NotifySpec {
    #[serde(default)]
    pub(super) kinds: std::collections::BTreeMap<String, NotifyKindSpec>,
}

#[derive(Debug, Deserialize, Default, Clone)]
pub(super) struct NotifyKindSpec {
    /// A critical kind ignores the recipient's mutes — a safety alert, not a
    /// digest. Declared, so a reviewer of the manifest sees which ones are.
    #[serde(default)]
    pub(super) critical: Option<bool>,
}

/// `"org": { "read": true }` — opt in to the people directory.
///
/// One flag, not a read/write pair like `StorageSpec`: there is no write. An app
/// naming a person is a reader of the org's roster, and letting a bundle EDIT
/// the directory would put tenant membership behind an app's manifest.
#[derive(Debug, Deserialize, Default, Clone)]
pub(super) struct OrgSpec {
    #[serde(default)]
    pub(super) read: Option<bool>,
}

/// `"decisions": { "enabled": true }` — opt in to `ctx.math`. A gate: the
/// decisions a run may name are the app's own, never listed here.
#[derive(Debug, Deserialize, Default, Clone)]
pub(super) struct DecisionsSpec {
    #[serde(default)]
    pub(super) enabled: Option<bool>,
}

/// `"platform": { "facts": true }` — opt in to `ctx.platform.facts()`. Read
/// only, like [`OrgSpec`]; the deployment's internal orgs are the second gate.
#[derive(Debug, Deserialize, Default, Clone)]
pub(super) struct PlatformSpec {
    #[serde(default)]
    pub(super) facts: Option<bool>,
}

#[derive(Debug, Deserialize, Default, Clone)]
pub(super) struct StorageSpec {
    #[serde(default)]
    pub(super) read: Option<bool>,
    #[serde(default)]
    pub(super) write: Option<bool>,
}

/// `webhook:` — makes a function reachable by an UNAUTHENTICATED POST from a
/// third party, with the platform verifying the sender before app code runs.
///
/// Declaring this is what opens the door; a function without it is not
/// reachable on the webhook route at all. And declaring it without a resolvable
/// secret is a 401, never an open endpoint: an unauthenticated route with no
/// signing secret lets anyone forge events against a workspace, which is the
/// same reasoning `oxy_api_world_model::toast_webhook` documents for failing closed.
///
/// Verification is the PLATFORM's job rather than the function's, deliberately.
/// A function could verify — `x-*` headers reach app code and `req.body` is the
/// raw bytes — but then an unverified request has already reached app code, and
/// a forgotten check is silent. Here it cannot be forgotten.
#[derive(Debug, Deserialize, Default, Clone)]
pub(super) struct WebhookSpec {
    /// Workspace-secret key holding the signing key(s).
    ///
    /// **Comma-separated for rotation.** Providers that support two live keys
    /// (Uber's `BASIC_HMAC` issues a pair) need both accepted at once, or a
    /// rotation drops every event signed with the key you have not adopted yet.
    /// Any match passes.
    #[serde(rename = "secretVar")]
    pub(super) secret_var: Option<String>,
    /// Header carrying the signature, e.g. `x-uber-signature`.
    ///
    /// Named per function rather than inferred: providers disagree
    /// (`x-hub-signature-256`, `stripe-signature`, `x-slack-signature`), and
    /// guessing would make an unrecognised provider fail as "no signature"
    /// instead of "you did not tell me where to look".
    #[serde(rename = "signatureHeader")]
    pub(super) signature_header: Option<String>,
    /// How the digest is encoded: `hex` (default) or `base64`.
    ///
    /// Uber sends lowercase hex; Toast sends base64. Both are HMAC-SHA256 over
    /// the raw body, so encoding is the only axis that varies here.
    #[serde(default)]
    pub(super) encoding: Option<String>,
    /// A fixed prefix the provider puts before the digest, stripped before
    /// decoding: GitHub sends `sha256=<hex>`, Shopify and Toast send a bare
    /// digest. Declared rather than sniffed, so a header whose prefix is
    /// missing or different is a mismatch, not a lucky parse.
    #[serde(rename = "signaturePrefix", default)]
    pub(super) signature_prefix: Option<String>,
}

/// `"on": "app/event"`, `"on": { "table": "db:schema.table" }`, or an array
/// of either.
#[derive(Debug, Deserialize, Clone)]
#[serde(untagged)]
pub(super) enum OnSpec {
    One(OnEntry),
    Many(Vec<OnEntry>),
}

/// One entry of `on`: an event type, or a table to watch. The strings are
/// validated where the manifest is checked
/// (`oxy_custom_apps_data::events::catalog::function_subscribes` and
/// `oxy_custom_apps_data::events::table::function_table_watches`), not here.
#[derive(Debug, Deserialize, Clone)]
#[serde(untagged)]
pub(super) enum OnEntry {
    Event(String),
    Table {
        #[allow(dead_code)]
        table: String,
    },
}

/// `"events": { "publish": ["statement.uploaded"] }`.
#[derive(Debug, Deserialize, Default, Clone)]
pub(super) struct EventsSpec {
    #[serde(default)]
    pub(super) publish: Vec<String>,
}

/// `"airhouse": { "enabled": true }` — a gate, like [`OltpSpec`]; it never names
/// the schema.
#[derive(Debug, Deserialize, Default, Clone)]
pub(super) struct AirhouseSpec {
    #[serde(default)]
    pub(super) enabled: Option<bool>,
}

#[derive(Debug, Deserialize, Default, Clone)]
pub(super) struct OltpSpec {
    /// Whether `ctx.oltp` is permitted. A pure GATE — it does NOT name the
    /// target. The writer is derived host-side from the app's own slug
    /// (`oxy_oltp::schema::app_writer_name`), so a manifest cannot point
    /// `ctx.oltp` at another app's schema.
    #[serde(default)]
    pub(super) enabled: Option<bool>,
}

/// The read gates on the org and the platform a manifest opens, each fail-closed.
impl FunctionManifestEntry {
    /// Whether `ctx.org.people()` is permitted (fail-closed default: false).
    pub(super) fn org_read(&self) -> bool {
        self.org.as_ref().and_then(|o| o.read).unwrap_or(false)
    }

    /// Whether `ctx.platform.facts()` is permitted by the manifest (fail-closed
    /// default: false). The deployment's internal orgs decide the rest.
    pub(super) fn platform_facts(&self) -> bool {
        self.platform
            .as_ref()
            .and_then(|p| p.facts)
            .unwrap_or(false)
    }

    /// Whether `ctx.math` is permitted (fail-closed default: false).
    pub(super) fn decisions(&self) -> bool {
        self.decisions
            .as_ref()
            .and_then(|d| d.enabled)
            .unwrap_or(false)
    }
}

impl FunctionManifestEntry {
    /// The qualified event types this function listens to, as written in `on`.
    // Read by the event admission and reconcile tasks that follow.
    #[allow(dead_code)]
    pub(super) fn subscribes(&self) -> Vec<String> {
        let entries: &[OnEntry] = match &self.on {
            None => &[],
            Some(OnSpec::One(entry)) => std::slice::from_ref(entry),
            Some(OnSpec::Many(entries)) => entries,
        };
        entries
            .iter()
            .filter_map(|entry| match entry {
                OnEntry::Event(event) => Some(event.clone()),
                OnEntry::Table { .. } => None,
            })
            .collect()
    }

    /// The bare event names this function may publish (`events.publish`).
    pub(super) fn publishes(&self) -> &[String] {
        self.events.as_ref().map_or(&[], |e| e.publish.as_slice())
    }

    /// The cache TTL if opted in with a positive value, else `None`.
    pub(super) fn cache_ttl(&self) -> Option<Duration> {
        self.cache
            .as_ref()
            .and_then(|c| c.ttl_seconds)
            .filter(|&s| s > 0)
            // Cap the TTL so a typo can't cache for years; a day is plenty for
            // the "don't recompute per page-load" use case.
            .map(|s| Duration::from_secs(s.min(86_400)))
    }

    /// Database names this function may write to via `ctx.warehouse` (empty →
    /// none; writes fail-closed). The §11.3 destination allowlist.
    pub(super) fn write_destinations(&self) -> Vec<String> {
        self.destinations.clone().unwrap_or_default()
    }

    /// Whether `ctx.secrets.set` is permitted (fail-closed default: false).
    pub(super) fn secrets_write(&self) -> bool {
        self.secrets.as_ref().and_then(|s| s.write).unwrap_or(false)
    }

    /// The platform actions this function asks for (fail-closed: nothing
    /// unless a block names exactly what it asks). An org admin's approval is
    /// the host's second gate.
    pub(super) fn platform_actions(&self) -> Vec<oxy_authz::Action> {
        self.oxygen
            .as_ref()
            .map(oxy_custom_apps::platform_access::PlatformActionSpecs::actions)
            .unwrap_or_default()
    }

    /// Whether `ctx.email.send` is permitted (fail-closed default: false).
    pub(super) fn email_send(&self) -> bool {
        self.email.as_ref().and_then(|e| e.send).unwrap_or(false)
    }

    /// The kinds `ctx.notify` may send, each mapped to whether it is critical.
    /// `None` when the capability is not declared (every call refused); an
    /// empty map when it is declared with no kinds (every call refused, with a
    /// message saying which kind to declare).
    pub(super) fn notify_kinds(&self) -> Option<std::collections::BTreeMap<String, bool>> {
        let spec = self.notify.as_ref()?;
        Some(
            spec.kinds
                .iter()
                .map(|(kind, k)| (kind.clone(), k.critical.unwrap_or(false)))
                .collect(),
        )
    }

    /// Whether `ctx.storage` reads (getDownloadUrl/get/head/list, and copy's
    /// source) are permitted (fail-closed default: false). The per-op mapping is
    /// `host::check_storage_capability`.
    pub(super) fn storage_read(&self) -> bool {
        self.storage.as_ref().and_then(|s| s.read).unwrap_or(false)
    }

    /// Whether `ctx.storage` writes (getUploadUrl/put/delete, and copy's
    /// destination) are permitted (fail-closed default: false).
    pub(super) fn storage_write(&self) -> bool {
        self.storage.as_ref().and_then(|s| s.write).unwrap_or(false)
    }

    /// Whether `ctx.oltp` is permitted for this function (fail-closed default:
    /// false). Only a GATE — the writer it targets is derived from the app's own
    /// slug, never from the manifest, so this cannot name another app's schema.
    pub(super) fn oltp_enabled(&self) -> bool {
        self.oltp.as_ref().and_then(|o| o.enabled).unwrap_or(false)
    }

    /// Whether `ctx.airhouse` is permitted (fail-closed default: false).
    pub(super) fn airhouse_enabled(&self) -> bool {
        self.airhouse
            .as_ref()
            .and_then(|a| a.enabled)
            .unwrap_or(false)
    }

    /// Customer warehouses this function declared a reason to write (empty →
    /// none; every customer-warehouse write is refused).
    pub(super) fn customer_warehouse_writes(&self) -> std::collections::BTreeMap<String, String> {
        self.customer_warehouse_writes.clone().unwrap_or_default()
    }

    /// Build a `RetryPolicy` for background runs from the manifest's `retries`
    /// block. `None` when retries aren't requested (no block, or `maxAttempts`
    /// ≤ 1) — the job then runs exactly once.
    pub(super) fn retry_policy(&self) -> Option<agentic_core::delegation::RetryPolicy> {
        use agentic_core::delegation::{BackoffStrategy, RetryPolicy};
        let spec = self.retries.as_ref()?;
        let max_attempts = spec.max_attempts?;
        if max_attempts <= 1 {
            return None;
        }
        let max_retries = (max_attempts - 1).min(MAX_JOB_RETRIES);
        // Exponential backoff (the queue doubles per attempt) clamped to a sane
        // window; a bad manifest can't set a zero or inverted delay.
        let initial = spec.min_timeout_ms.unwrap_or(1_000).max(1);
        let max_delay = spec.max_timeout_ms.unwrap_or(30_000).max(initial);
        Some(RetryPolicy {
            max_retries,
            backoff: BackoffStrategy::Exponential {
                initial_delay_ms: initial,
                max_delay_ms: max_delay,
            },
            retry_on: Vec::new(),
        })
    }
}

/// The read plane's two fields.
// Read by the read plane's host and route cache, which follow.
#[allow(dead_code)]
impl FunctionManifestEntry {
    /// Whether the function declared `readOnly: true`.
    pub(super) fn read_only(&self) -> bool {
        self.read_only == Some(true)
    }

    /// How long a result may be reused, when it may: only for a read-only
    /// function with a route that declares `reactive`. `maxAgeSeconds`
    /// defaults and is bounded as publish checks it, so a stored value
    /// outside the bounds is clamped rather than trusted.
    pub(super) fn reactive_max_age(&self) -> Option<Duration> {
        use oxy_custom_apps::function_read_plane::{DEFAULT_MAX_AGE_SECS, MAX_AGE_SECS};
        if !self.read_only() || self.route == Some(false) {
            return None;
        }
        let reactive = self.reactive.as_ref()?;
        let secs = reactive.max_age_seconds.unwrap_or(DEFAULT_MAX_AGE_SECS);
        Some(Duration::from_secs(secs.clamp(1, MAX_AGE_SECS)))
    }
}

#[cfg(test)]
#[path = "manifest_entry_tests.rs"]
mod tests;
