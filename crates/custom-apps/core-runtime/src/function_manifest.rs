//! What a function's entry in `oxy-app.json` declares, as the host reads it
//! (the subset relevant to invocation). Publish checks the same entry first
//! (`oxy_custom_apps::{function_schema, function_read_plane}`), so a stored
//! build only holds what those checks let through.
//!
//! Down from `oxy-api-custom-apps` (`custom_apps_functions::manifest_entry`)
//! in custom-apps split C6-prep, so the function runtime, the environment
//! schedules and the app events read one parse. The `oxygen` block's type is
//! `oxy-access`' (`platform_access::PlatformActionSpecs`), which this
//! crate may not name, so it is the [`FunctionManifestEntry`] type parameter:
//! every reader names that type, and the same struct accepts and rejects the
//! same manifests. [`function_task_policy`] and [`function_webhook_contract`]
//! take it the same way.

use std::time::Duration;

use serde::Deserialize;

#[derive(Debug, Deserialize, Default)]
#[serde(bound(deserialize = "Oxygen: Deserialize<'de>"))]
pub struct FunctionManifestEntry<Oxygen> {
    #[serde(default)]
    pub route: Option<bool>,
    /// `"devices": true` — a bound frontline device (a store till) may call
    /// this function's route with its own device token, nobody signed in.
    /// Absent or `false` refuses every device call (`FunctionNotForDevices`),
    /// so no function an app shipped before this existed starts accepting
    /// them. Only meaningful beside an active route: the SDK refuses it with
    /// `route: false`, and the host reads `== Some(true)` itself.
    #[serde(default)]
    pub devices: Option<bool>,
    /// `"pipelineSource": true`: the function is an Airconductor pipeline's
    /// source (pipelines design §3.2). Only the pipeline's page executor
    /// starts it: it is never served over HTTP ([`Self::served_over_http`]),
    /// publish refuses any other trigger on it, and the queued path admits
    /// it under the `pipeline` trigger only.
    #[serde(default, rename = "pipelineSource")]
    pub pipeline_source: Option<bool>,
    #[serde(default, rename = "timeoutSeconds")]
    pub timeout_seconds: Option<u32>,
    #[serde(default, rename = "rateLimitPerMinute")]
    pub rate_limit_per_minute: Option<u64>,
    /// Raise this function's `ctx.fetch` response ceiling above the 10 MiB
    /// default. Opt-in per function rather than a global env var, because the
    /// cap protects a SHARED process: one serve instance hosts many apps, and a
    /// response is read fully into memory and then into a JS string (×1.33 when
    /// base64). One app needing a large document should not raise the ceiling
    /// for every app beside it.
    #[serde(default)]
    pub fetch: Option<FetchSpec>,
    /// Opt-in result caching. Absent → never cached (the safe default for a
    /// side-effectful function). Present with a positive `ttlSeconds` → a route
    /// invocation's result is cached per (build, function, user, body) for that
    /// window. Only declare this for read-only / idempotent functions.
    #[serde(default)]
    pub cache: Option<CacheSpec>,
    /// Databases this function's `ctx.warehouse.*` writes may target. Absent or
    /// empty → the function may NOT write to any database (fail-closed): a write
    /// is rejected before any connector — and therefore any ephemeral credential
    /// — is built. Read-only functions omit it. This is the §11.3 app-scoped
    /// destination allowlist; without it a function could `ctx.warehouse.exec`
    /// arbitrary DDL/DML against the project's source warehouse.
    #[serde(default)]
    pub destinations: Option<Vec<String>>,
    /// Opt-in capability to write app-scoped secrets via `ctx.secrets.set`
    /// (fail-closed: absent → writes rejected). Only the app's own
    /// `apps/<app_id>/` namespace is writable. Declare for functions that
    /// persist state (e.g. a scheduled token-refresher).
    #[serde(default)]
    pub secrets: Option<SecretsSpec>,
    /// Opt-in capability to send email via `ctx.email.send` (fail-closed: absent
    /// → sends rejected). The platform controls the `from` address; the function
    /// may set `replyTo` only. Declare for functions that email end-users.
    #[serde(default)]
    pub email: Option<EmailSpec>,
    /// Opt-in capability for `ctx.notify` — tell people in this org something,
    /// by user, role-at-location or team (fail-closed: absent → every call
    /// rejected). The platform resolves who and how; the function never sees
    /// an address. Each `kind` the function sends is declared here, because a
    /// kind is what a person mutes, and `critical: true` is a kind they cannot.
    #[serde(default)]
    pub notify: Option<NotifySpec>,
    /// Opt-in capability for `ctx.storage` (fail-closed: absent → all storage ops
    /// rejected). `read` permits getDownloadUrl/list/get; `write` permits
    /// getUploadUrl/put. Scoped to the app's own `customer-app-storage/<app_id>/`
    /// silo. Declare for functions that accept uploads or serve stored files.
    #[serde(default)]
    pub storage: Option<StorageSpec>,
    /// Opt-in capability for `ctx.oltp` — read/write the app's OWN per-org OLTP
    /// schema on the managed Postgres tenant, and nothing else (fail-closed:
    /// absent → every `ctx.oltp` call rejected). A pure GATE: the target schema
    /// is `app_<writer>` where the writer is DERIVED from the app's own slug
    /// host-side, never taken from here — so a manifest cannot point `ctx.oltp`
    /// at another app's schema. The resolved role has DML rights on that one
    /// schema, reaching neither another app's data nor the analyst-visible
    /// `raw_*` schemas. The writer must be provisioned first.
    #[serde(default)]
    pub oltp: Option<OltpSpec>,
    /// Opt-in capability for `ctx.airhouse` — the app's own facts in its
    /// workspace's Airhouse (fail-closed: absent → every `ctx.airhouse` call
    /// rejected). A pure GATE like `oltp`: the schema is `app_<writer>`, derived
    /// from the app's slug host-side, so a manifest cannot name another app's.
    #[serde(default)]
    pub airhouse: Option<AirhouseSpec>,
    /// Customer warehouses this function may write to anyway, each mapped to the
    /// reason. Customer warehouses are read-only to apps; a database in
    /// `destinations` that is one is refused unless it is named here too.
    #[serde(default, rename = "customerWarehouseWrites")]
    pub customer_warehouse_writes: Option<std::collections::BTreeMap<String, String>>,
    #[serde(default)]
    pub webhook: Option<WebhookSpec>,
    /// `"mail": { "allowFrom": [...] }`: the function starts for an email sent to
    /// the app's address (`mail_in`). `{}` takes mail from the org's members
    /// only; `allowFrom` adds senders.
    #[serde(default)]
    pub mail: Option<MailSpec>,
    /// Events this function listens to: a qualified `<app>/<event>` string or an
    /// array of them. A function may also have a `route`, `schedule` or
    /// `webhook`. The strings are validated where the manifest is checked
    /// (`oxy_custom_apps_data::events::catalog::function_subscribes`), not here.
    #[serde(default)]
    pub on: Option<OnSpec>,
    /// Opt-in capability to publish events: `"events": { "publish": [...] }`
    /// names the events from the app's `events` catalogue this function may
    /// publish (fail-closed: absent → publishing rejected).
    #[serde(default)]
    pub events: Option<EventsSpec>,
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
    pub org: Option<OrgSpec>,
    /// Opt-in capability for `ctx.platform.facts()` — ids and counts about
    /// every org on the deployment (fail-closed: absent → the call is
    /// rejected). Necessary, not sufficient: the host also requires the app's
    /// org to be one of the deployment's internal orgs (`OXY_INTERNAL_ORGS`),
    /// so declaring it in a customer's app opens nothing. For the internal app
    /// staff read accounts in.
    #[serde(default)]
    pub platform: Option<PlatformSpec>,
    /// Opt-in capability for `ctx.llm.complete()` — one call on the workspace's
    /// own model, made by the host (fail-closed: absent → the call is rejected,
    /// in every environment).
    #[serde(default)]
    pub llm: Option<LlmSpec>,
    /// Opt-in capability for `ctx.math` — start and read the app's own
    /// decision runs (fail-closed: absent → every call rejected, in every
    /// environment).
    #[serde(default)]
    pub decisions: Option<DecisionsSpec>,
    /// `"oxygen": { … }` — the platform actions this function asks for, which
    /// it calls under `ctx.oxygen` (`"frontline": { "devices": "manage" }`,
    /// `"sourceUploads": { "pipelines": [...] }`). Asks, never grants: an org admin approves it
    /// (`oxy_authn::token::app_access`), and the host refuses the op until
    /// then. Read by `oxy_access::platform_access`, the one reader the
    /// approval page also uses.
    #[serde(default)]
    pub oxygen: Option<Oxygen>,
    /// Retry policy for **background** runs (scheduled or manual job triggers) —
    /// absent → a job run is attempted once. Route invocations are request-scoped
    /// and never retried. Maps to the durable queue's `RetryPolicy` so a transient
    /// failure re-runs the whole isolate with exponential backoff. See the Oxy
    /// Function Jobs design (2026-07-10).
    #[serde(default)]
    pub retries: Option<RetriesSpec>,
    /// `"concurrency": { "group": "model", "max": 3 }`: at most `max` queued
    /// runs of the functions in `group`, in one app environment, are leased
    /// at once ([`function_concurrency`]). Route calls are not counted. Read
    /// leniently: a build stored before publish checked the field may hold
    /// anything there.
    #[serde(default, deserialize_with = "lenient")]
    pub concurrency: Option<agentic_core::concurrency_group::GroupSpec>,
    /// `"readOnly": true`: the function promises to only read
    /// (`internal-docs/custom-app-function-read-plane.md`). Publish refuses it
    /// beside a capability that writes or sends
    /// (`oxy_custom_apps::function_read_plane`). Read leniently, like
    /// `reactive`: a value of another type reads as absent.
    #[serde(default, rename = "readOnly", deserialize_with = "lenient")]
    pub read_only: Option<bool>,
    /// `"reactive": { "maxAgeSeconds": N }`: a read-only route function's
    /// result may be reused for up to N seconds ([`Self::reactive_max_age`]).
    #[serde(default, deserialize_with = "lenient")]
    pub reactive: Option<ReactiveSpec>,
}

/// `"reactive": { "maxAgeSeconds": 300 }`. Publish refuses any other key.
#[derive(Debug, Deserialize, Default, Clone)]
pub struct ReactiveSpec {
    #[serde(default, rename = "maxAgeSeconds")]
    pub max_age_seconds: Option<u64>,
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
pub struct RetriesSpec {
    #[serde(rename = "maxAttempts")]
    pub max_attempts: Option<u32>,
    #[serde(rename = "minTimeoutMs")]
    pub min_timeout_ms: Option<u64>,
    #[serde(rename = "maxTimeoutMs")]
    pub max_timeout_ms: Option<u64>,
}

/// Hard cap on retries a manifest can request, so a typo (`maxAttempts: 9999`)
/// can't wedge the queue re-running a persistently-failing function forever.
pub const MAX_JOB_RETRIES: u32 = 10;

/// How often a mail function is tried when its manifest has no `retries`.
pub const MAIL_ATTEMPTS: u32 = 3;

#[derive(Debug, Deserialize, Default, Clone)]
pub struct CacheSpec {
    #[serde(rename = "ttlSeconds")]
    pub ttl_seconds: Option<u64>,
}

#[derive(Debug, Deserialize, Default, Clone)]
pub struct FetchSpec {
    #[serde(default, rename = "maxResponseBytes")]
    pub max_response_bytes: Option<u64>,
}

#[derive(Debug, Deserialize, Default, Clone)]
pub struct SecretsSpec {
    #[serde(default)]
    pub write: Option<bool>,
}

#[derive(Debug, Deserialize, Default, Clone)]
pub struct EmailSpec {
    #[serde(default)]
    pub send: Option<bool>,
}

/// `"notify": { "kinds": { "list_overdue": {}, "safety": { "critical": true } } }`.
#[derive(Debug, Deserialize, Default, Clone)]
pub struct NotifySpec {
    #[serde(default)]
    pub kinds: std::collections::BTreeMap<String, NotifyKindSpec>,
}

#[derive(Debug, Deserialize, Default, Clone)]
pub struct NotifyKindSpec {
    /// A critical kind ignores the recipient's mutes — a safety alert, not a
    /// digest. Declared, so a reviewer of the manifest sees which ones are.
    #[serde(default)]
    pub critical: Option<bool>,
}

/// `"org": { "read": true }` — opt in to the people directory.
///
/// One flag, not a read/write pair like `StorageSpec`: there is no write. An app
/// naming a person is a reader of the org's roster, and letting a bundle EDIT
/// the directory would put tenant membership behind an app's manifest.
#[derive(Debug, Deserialize, Default, Clone)]
pub struct OrgSpec {
    #[serde(default)]
    pub read: Option<bool>,
}

/// `"decisions": { "enabled": true }` — opt in to `ctx.math`. A gate: the
/// decisions a run may name are the app's own, never listed here.
#[derive(Debug, Deserialize, Default, Clone)]
pub struct DecisionsSpec {
    #[serde(default)]
    pub enabled: Option<bool>,
}

/// `"platform": { "facts": true }` — opt in to `ctx.platform.facts()`. Read
/// only, like [`OrgSpec`]; the deployment's internal orgs are the second gate.
#[derive(Debug, Deserialize, Default, Clone)]
pub struct PlatformSpec {
    #[serde(default)]
    pub facts: Option<bool>,
}

/// `"llm": { "enabled": true }` — opt in to `ctx.llm.complete()`. A gate: the
/// model a call may name is the workspace's own, never listed here.
#[derive(Debug, Deserialize, Default, Clone)]
pub struct LlmSpec {
    #[serde(default)]
    pub enabled: Option<bool>,
}

#[derive(Debug, Deserialize, Default, Clone)]
pub struct StorageSpec {
    #[serde(default)]
    pub read: Option<bool>,
    #[serde(default)]
    pub write: Option<bool>,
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
pub struct WebhookSpec {
    /// Workspace-secret key holding the signing key(s).
    ///
    /// **Comma-separated for rotation.** Providers that support two live keys
    /// (Uber's `BASIC_HMAC` issues a pair) need both accepted at once, or a
    /// rotation drops every event signed with the key you have not adopted yet.
    /// Any match passes.
    #[serde(rename = "secretVar")]
    pub secret_var: Option<String>,
    /// Header carrying the signature, e.g. `x-uber-signature`.
    ///
    /// Named per function rather than inferred: providers disagree
    /// (`x-hub-signature-256`, `stripe-signature`, `x-slack-signature`), and
    /// guessing would make an unrecognised provider fail as "no signature"
    /// instead of "you did not tell me where to look".
    #[serde(rename = "signatureHeader")]
    pub signature_header: Option<String>,
    /// How the digest is encoded: `hex` (default) or `base64`.
    ///
    /// Uber sends lowercase hex; Toast sends base64. Both are HMAC-SHA256 over
    /// the raw body, so encoding is the only axis that varies here.
    #[serde(default)]
    pub encoding: Option<String>,
    /// A fixed prefix the provider puts before the digest, stripped before
    /// decoding: GitHub sends `sha256=<hex>`, Shopify and Toast send a bare
    /// digest. Declared rather than sniffed, so a header whose prefix is
    /// missing or different is a mismatch, not a lucky parse.
    #[serde(rename = "signaturePrefix", default)]
    pub signature_prefix: Option<String>,
}

/// `mail:` — makes a function the app's inbound-mail handler. Declaring it opens
/// the app's address to deliveries; a function without it is not one.
///
/// Who may send is the platform's decision before app code runs: an org
/// member, or an address in `allowFrom` (an exact address or `*@domain`,
/// compared lower-case). Anyone else's mail is held, not delivered
/// (`mail_in::policy`).
#[derive(Debug, Deserialize, Default, Clone)]
pub struct MailSpec {
    #[serde(default, rename = "allowFrom")]
    pub allow_from: Option<Vec<String>>,
}

/// `"on": "app/event"`, `"on": { "table": "db:schema.table" }`, or an array
/// of either.
#[derive(Debug, Deserialize, Clone)]
#[serde(untagged)]
pub enum OnSpec {
    One(OnEntry),
    Many(Vec<OnEntry>),
}

/// One entry of `on`: an event type, or a table to watch. The strings are
/// validated where the manifest is checked
/// (`oxy_custom_apps_data::events::catalog::function_subscribes` and
/// `oxy_custom_apps_data::events::table::function_table_watches`), not here.
#[derive(Debug, Deserialize, Clone)]
#[serde(untagged)]
pub enum OnEntry {
    Event(String),
    Table {
        #[allow(dead_code)]
        table: String,
    },
}

/// `"events": { "publish": ["statement.uploaded"] }`.
#[derive(Debug, Deserialize, Default, Clone)]
pub struct EventsSpec {
    #[serde(default)]
    pub publish: Vec<String>,
}

/// `"airhouse": { "enabled": true }` — a gate, like [`OltpSpec`]; it never names
/// the schema.
#[derive(Debug, Deserialize, Default, Clone)]
pub struct AirhouseSpec {
    #[serde(default)]
    pub enabled: Option<bool>,
}

#[derive(Debug, Deserialize, Default, Clone)]
pub struct OltpSpec {
    /// Whether `ctx.oltp` is permitted. A pure GATE — it does NOT name the
    /// target. The writer is derived host-side from the app's own slug
    /// (`oxy_oltp::schema::app_writer_name`), so a manifest cannot point
    /// `ctx.oltp` at another app's schema.
    #[serde(default)]
    pub enabled: Option<bool>,
}

/// The read gates on the org and the platform a manifest opens, each fail-closed.
impl<Oxygen> FunctionManifestEntry<Oxygen> {
    /// Whether `ctx.org.*` is permitted (fail-closed default: false). A
    /// frontline device's run gets only its own location's places and
    /// assignments from it (`factory::capabilities::for_the_caller`).
    pub fn org_read(&self) -> bool {
        self.org.as_ref().and_then(|o| o.read).unwrap_or(false)
    }

    /// Whether `ctx.platform.facts()` is permitted by the manifest (fail-closed
    /// default: false). The deployment's internal orgs decide the rest.
    pub fn platform_facts(&self) -> bool {
        self.platform
            .as_ref()
            .and_then(|p| p.facts)
            .unwrap_or(false)
    }

    /// Whether `ctx.llm.complete()` is permitted (fail-closed default: false).
    pub fn llm_enabled(&self) -> bool {
        self.llm.as_ref().and_then(|l| l.enabled).unwrap_or(false)
    }

    /// Whether `ctx.math` is permitted (fail-closed default: false).
    pub fn decisions(&self) -> bool {
        self.decisions
            .as_ref()
            .and_then(|d| d.enabled)
            .unwrap_or(false)
    }
}

impl<Oxygen> FunctionManifestEntry<Oxygen> {
    /// The qualified event types this function listens to, as written in `on`.
    // Read by the event admission and reconcile tasks that follow.
    #[allow(dead_code)]
    pub fn subscribes(&self) -> Vec<String> {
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
    pub fn publishes(&self) -> &[String] {
        self.events.as_ref().map_or(&[], |e| e.publish.as_slice())
    }

    /// The cache TTL if opted in with a positive value, else `None`.
    pub fn cache_ttl(&self) -> Option<Duration> {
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
    pub fn write_destinations(&self) -> Vec<String> {
        self.destinations.clone().unwrap_or_default()
    }

    /// Whether `ctx.secrets.set` is permitted (fail-closed default: false).
    pub fn secrets_write(&self) -> bool {
        self.secrets.as_ref().and_then(|s| s.write).unwrap_or(false)
    }

    /// Whether `ctx.email.send` is permitted (fail-closed default: false).
    pub fn email_send(&self) -> bool {
        self.email.as_ref().and_then(|e| e.send).unwrap_or(false)
    }

    /// The kinds `ctx.notify` may send, each mapped to whether it is critical.
    /// `None` when the capability is not declared (every call refused); an
    /// empty map when it is declared with no kinds (every call refused, with a
    /// message saying which kind to declare).
    pub fn notify_kinds(&self) -> Option<std::collections::BTreeMap<String, bool>> {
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
    pub fn storage_read(&self) -> bool {
        self.storage.as_ref().and_then(|s| s.read).unwrap_or(false)
    }

    /// Whether `ctx.storage` writes (getUploadUrl/put/delete, and copy's
    /// destination) are permitted (fail-closed default: false).
    pub fn storage_write(&self) -> bool {
        self.storage.as_ref().and_then(|s| s.write).unwrap_or(false)
    }

    /// Whether `ctx.oltp` is permitted for this function (fail-closed default:
    /// false). Only a GATE — the writer it targets is derived from the app's own
    /// slug, never from the manifest, so this cannot name another app's schema.
    pub fn oltp_enabled(&self) -> bool {
        self.oltp.as_ref().and_then(|o| o.enabled).unwrap_or(false)
    }

    /// Whether `ctx.airhouse` is permitted (fail-closed default: false).
    pub fn airhouse_enabled(&self) -> bool {
        self.airhouse
            .as_ref()
            .and_then(|a| a.enabled)
            .unwrap_or(false)
    }

    /// Customer warehouses this function declared a reason to write (empty →
    /// none; every customer-warehouse write is refused).
    pub fn customer_warehouse_writes(&self) -> std::collections::BTreeMap<String, String> {
        self.customer_warehouse_writes.clone().unwrap_or_default()
    }

    /// Build a `RetryPolicy` for background runs from the manifest's `retries`
    /// block. `None` when retries aren't requested (no block, or `maxAttempts`
    /// ≤ 1) — the job then runs exactly once.
    pub fn retry_policy(&self) -> Option<agentic_core::delegation::RetryPolicy> {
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

/// The read plane's two fields, read at the route door (`read_plane::route`).
impl<Oxygen> FunctionManifestEntry<Oxygen> {
    /// Whether the function declared `readOnly: true`.
    pub fn read_only(&self) -> bool {
        self.read_only == Some(true)
    }
}

/// Resolve the durable-queue `TaskPolicy` for a background function job from its
/// raw manifest JSON (the `app_functions.manifest_json` value), parsed as a
/// whole with `Oxygen` for the `oxygen` block (`PlatformActionSpecs`). `None`
/// when the function requests no retries, or when the entry does not parse.
/// Single construction site for both the scheduled fire (serialized into the
/// schedule's `variables` at publish) and the manual trigger (built in-host) —
/// so the two paths can't drift.
pub fn function_task_policy<Oxygen: serde::de::DeserializeOwned>(
    manifest: &serde_json::Value,
) -> Option<agentic_core::delegation::TaskPolicy> {
    let entry: FunctionManifestEntry<Oxygen> = serde_json::from_value(manifest.clone()).ok()?;
    let retry = entry.retry_policy()?;
    Some(agentic_core::delegation::TaskPolicy {
        retry: Some(retry),
        fallback_targets: Vec::new(),
    })
}

/// [`function_task_policy`] for a run an email started: a function that says
/// nothing about `retries` is tried [`MAIL_ATTEMPTS`] times, seconds apart.
///
/// Nobody is waiting on the other end to send the message again, so a model
/// timeout or a restart must not lose it. A function that must run once says so
/// (`"retries": { "maxAttempts": 1 }`).
pub fn mail_task_policy<Oxygen: serde::de::DeserializeOwned>(
    manifest: &serde_json::Value,
) -> Option<agentic_core::delegation::TaskPolicy> {
    use agentic_core::delegation::{BackoffStrategy, RetryPolicy, TaskPolicy};
    let entry: FunctionManifestEntry<Oxygen> = serde_json::from_value(manifest.clone()).ok()?;
    if entry.retries.is_some() {
        return function_task_policy::<Oxygen>(manifest);
    }
    Some(TaskPolicy {
        retry: Some(RetryPolicy {
            max_retries: MAIL_ATTEMPTS - 1,
            backoff: BackoffStrategy::Exponential {
                initial_delay_ms: 5_000,
                max_delay_ms: 60_000,
            },
            retry_on: Vec::new(),
        }),
        fallback_targets: Vec::new(),
    })
}

/// The concurrency group a function is in, from its raw manifest JSON, parsed
/// as [`function_task_policy`] parses it. `None` when it names none, when the
/// block is not one publish accepts (`GroupSpec::checked`), or when the entry
/// does not parse. Every queued writer resolves it here (the host's seeds, and
/// the schedule reconcile that stamps it for the cron fire), beside the retry
/// policy, so the paths cannot drift.
pub fn function_concurrency<Oxygen: serde::de::DeserializeOwned>(
    manifest: &serde_json::Value,
) -> Option<agentic_core::concurrency_group::GroupSpec> {
    let entry: FunctionManifestEntry<Oxygen> = serde_json::from_value(manifest.clone()).ok()?;
    entry.concurrency?.checked()
}

/// The webhook contract a function declares, from its raw `manifest_json`,
/// parsed as [`function_task_policy`] parses it.
///
/// `None` means the function did not declare one, which the route treats as
/// "not a webhook endpoint" — a 404, not a 401. Telling an anonymous caller
/// apart "wrong signature" from "no such endpoint" is a small thing, but the
/// route is unauthenticated, so it is the only thing separating a probe from a
/// map of every function an app has.
pub fn function_webhook_contract<Oxygen: serde::de::DeserializeOwned>(
    manifest: &serde_json::Value,
) -> Option<crate::function_trigger::WebhookContract> {
    let entry: FunctionManifestEntry<Oxygen> = serde_json::from_value(manifest.clone()).ok()?;
    let w = entry.webhook?;
    Some(crate::function_trigger::WebhookContract {
        secret_var: w.secret_var?,
        signature_header: w.signature_header?,
        encoding: w.encoding.unwrap_or_else(|| "hex".to_string()),
        signature_prefix: w.signature_prefix.filter(|p| !p.is_empty()),
    })
}

/// The mail contract a function declares, from its raw `manifest_json`, parsed
/// as [`function_task_policy`] parses it. `None` means the function declares no
/// `mail` block, so no mail is delivered to it.
pub fn function_mail_contract<Oxygen: serde::de::DeserializeOwned>(
    manifest: &serde_json::Value,
) -> Option<crate::function_trigger::MailContract> {
    let entry: FunctionManifestEntry<Oxygen> = serde_json::from_value(manifest.clone()).ok()?;
    let mail = entry.mail?;
    Some(crate::function_trigger::MailContract {
        allow_from: mail
            .allow_from
            .unwrap_or_default()
            .iter()
            .map(|pattern| pattern.trim().to_ascii_lowercase())
            .filter(|pattern| !pattern.is_empty())
            .collect(),
    })
}

/// Whether a function is served at `POST /customer-apps/<org>/<app>/fn/<name>`, from the two
/// things its manifest says: `route`, and whether it declares `mail`. The one place the rule is
/// written; the `/fn` handler and the console's route badge both ask it.
///
/// A function with no `mail` is served unless `route: false`. A function that declares `mail` is
/// served only on an explicit `route: true`: any signed-in user of the app could otherwise post a
/// body shaped like a delivered mail (`{"_trigger":"mail",...}`) and have it taken as real.
pub fn function_served_over_http(route: Option<bool>, declares_mail: bool) -> bool {
    if declares_mail {
        route == Some(true)
    } else {
        route != Some(false)
    }
}

impl<Oxygen> FunctionManifestEntry<Oxygen> {
    /// [`function_served_over_http`] for this entry.
    /// A pipeline source is never served, whatever `route` says.
    pub fn served_over_http(&self) -> bool {
        self.pipeline_source != Some(true)
            && function_served_over_http(self.route, self.mail.is_some())
    }
}

#[cfg(test)]
mod served_over_http_tests {
    use super::function_served_over_http as served;

    /// A pipeline source is never served, `route: true` included: only its
    /// page executor starts it.
    #[test]
    fn a_pipeline_source_is_never_served() {
        for route in [None, Some(true), Some(false)] {
            let mut json = serde_json::json!({ "pipelineSource": true });
            if let Some(r) = route {
                json["route"] = serde_json::json!(r);
            }
            let entry: super::FunctionManifestEntry<serde_json::Value> =
                serde_json::from_value(json).unwrap();
            assert!(!entry.served_over_http(), "route {route:?}");
        }
        let plain: super::FunctionManifestEntry<serde_json::Value> =
            serde_json::from_value(serde_json::json!({ "pipelineSource": false })).unwrap();
        assert!(plain.served_over_http());
    }

    #[test]
    fn the_table() {
        // (route, declares mail, served)
        for (route, mail, expected) in [
            (None, false, true),
            (Some(true), false, true),
            (Some(false), false, false),
            (None, true, false),
            (Some(true), true, true),
            (Some(false), true, false),
        ] {
            assert_eq!(
                served(route, mail),
                expected,
                "route {route:?}, mail {mail}"
            );
        }
    }
}

#[cfg(test)]
mod mail_contract_tests {
    use super::*;
    use crate::function_trigger::MailContract;

    fn contract(json: serde_json::Value) -> Option<MailContract> {
        function_mail_contract::<serde_json::Value>(&json)
    }

    #[test]
    fn an_empty_mail_block_is_a_contract_that_takes_members_only() {
        assert_eq!(
            contract(serde_json::json!({ "mail": {} })),
            Some(MailContract { allow_from: vec![] })
        );
    }

    #[test]
    fn allow_from_is_read_lower_case() {
        assert_eq!(
            contract(
                serde_json::json!({ "mail": { "allowFrom": ["*@Costco.com", " AP@Vendor.example "] } })
            ),
            Some(MailContract {
                allow_from: vec!["*@costco.com".into(), "ap@vendor.example".into()]
            })
        );
    }

    #[test]
    fn a_function_with_no_mail_block_is_not_a_mail_endpoint() {
        assert_eq!(contract(serde_json::json!({ "route": true })), None);
        assert_eq!(contract(serde_json::json!({ "mail": null })), None);
    }
}

#[cfg(test)]
mod llm_gate_tests {
    use super::*;

    /// An entry as `oxy-app.json` writes it, with no `oxygen` block to type.
    fn entry(json: serde_json::Value) -> FunctionManifestEntry<serde_json::Value> {
        serde_json::from_value(json).expect("a function entry")
    }

    #[test]
    fn llm_enabled_true_opens_the_gate() {
        assert!(entry(serde_json::json!({ "llm": { "enabled": true } })).llm_enabled());
    }

    #[test]
    fn llm_enabled_false_keeps_it_shut() {
        assert!(!entry(serde_json::json!({ "llm": { "enabled": false } })).llm_enabled());
    }

    #[test]
    fn an_absent_or_empty_llm_block_keeps_it_shut() {
        assert!(!entry(serde_json::json!({})).llm_enabled());
        assert!(!entry(serde_json::json!({ "llm": {} })).llm_enabled());
    }

    /// Like `platform`'s block, an unknown key is ignored and opens nothing.
    #[test]
    fn an_unknown_llm_key_is_ignored_like_platforms() {
        assert!(
            entry(serde_json::json!({ "platform": { "other": true } }))
                .platform
                .is_some()
        );
        assert!(!entry(serde_json::json!({ "llm": { "other": true } })).llm_enabled());
        assert!(entry(serde_json::json!({ "llm": { "enabled": true, "other": 1 } })).llm_enabled());
    }
}

#[cfg(test)]
mod concurrency_tests {
    use super::*;
    use agentic_core::concurrency_group::GroupSpec;

    fn group(json: serde_json::Value) -> Option<GroupSpec> {
        function_concurrency::<serde_json::Value>(&json)
    }

    #[test]
    fn a_declared_group_is_read_with_its_max() {
        assert_eq!(
            group(
                serde_json::json!({ "task": true, "concurrency": { "group": "model", "max": 3 } })
            ),
            Some(GroupSpec {
                group: "model".to_string(),
                max: 3
            })
        );
    }

    /// A block publish refuses is no group, and never fails the entry: the
    /// rest of the function still parses.
    #[test]
    fn a_block_publish_would_refuse_is_no_group_and_spoils_nothing_else() {
        for bad in [
            serde_json::json!({ "group": "model", "max": 0 }),
            serde_json::json!({ "group": "model", "max": 17 }),
            serde_json::json!({ "group": "Model", "max": 3 }),
            serde_json::json!({ "group": "model" }),
            serde_json::json!("model"),
        ] {
            let spec = serde_json::json!({ "timeoutSeconds": 30, "concurrency": bad });
            assert_eq!(group(spec.clone()), None, "{spec}");
            let entry: FunctionManifestEntry<serde_json::Value> =
                serde_json::from_value(spec).expect("the entry still parses");
            assert_eq!(entry.timeout_seconds, Some(30));
        }
        assert_eq!(group(serde_json::json!({ "route": true })), None);
    }
}
