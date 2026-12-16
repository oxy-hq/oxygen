//! Service-account-backed credential broker.
//!
//! Mints short-lived per-(workspace, subject, role) ephemeral wire-protocol
//! credentials by calling the Airhouse Admin API's
//! `POST /admin/v1/tenants/{tenant}/tokens` endpoint. The bearer used to
//! authenticate the mint is the per-tenant SA bearer that
//! [`crate::TenantProvisioner`] sealed onto `airhouse_tenants` at provision
//! time.
//!
//! # Caching
//!
//! Mints are cached in process memory keyed by
//! `(workspace_id, subject, role)` — for a preview, the subject includes the
//! schemas its Writer is scoped to. A cached entry is returned as long as
//! its `expires_at` is more than [`CACHE_REFRESH_BUFFER`] in the future; once
//! within the buffer we mint fresh so the caller doesn't get an
//! about-to-expire credential. Multi-replica oxy multiplies the mint load
//! per SA — the airhouse-side default 60/min cap is the relevant ceiling
//! and is monitored by `airhouse_mints_rate_limited_total`.
//!
//! Two known cache rough edges, tracked as TODOs in the call sites:
//! - Thundering herd: two concurrent calls for the same key both miss and
//!   both mint. Per-key single-flight is the right fix; not yet
//!   implemented.
//! - Unbounded growth: entries are removed only on explicit eviction or
//!   cache-key churn. There is no proactive sweep for expired or unused
//!   keys.
//!
//! # Auth-failure handling
//!
//! [`AirhouseTokenBroker::evict_and_remint`] exists for connectors that
//! observe a SCRAM 28P01 (e.g. because the broker cache lagged a remote
//! revoke) and want to drop the stale cache entry and mint fresh. The
//! current connectors call mint and surface auth failures verbatim — they
//! do not retry. Wiring an evict-and-remint pass into the connectors is a
//! tracked follow-up; meanwhile a freshly rotated SA briefly forces every
//! caller with a stale cache entry to fail until they reload.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use entity::platform_db::PlatformDb;
use entity::platform_db::binding::{self, Binding};
use entity::workspace_members::WorkspaceRole;
use oxy_shared::errors::OxyError;
use rand::RngExt;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
use thiserror::Error;
use tokio::sync::RwLock;
use tracing::{info, instrument, warn};
use uuid::Uuid;

use crate::admin::{
    AirhouseAdminClient, AirhouseError, EphemeralCredential, MintClaims, TokenAuth, UserRole,
};
use crate::entity::Tenants as AirhouseTenants;
use crate::entity::tenants::{self as airhouse_tenants};
use crate::platform::SharedPlatformDb;

/// Workspace-preview credentials: [`BrokerSubject::Preview`] and
/// [`AirhouseTokenBroker::mint_for_preview`].
#[cfg(feature = "preview-sql")]
mod preview;
mod read_only;

/// Refresh a cached credential when it's within this many seconds of its
/// `expires_at`. Picked so a slow caller (60s+ between checking cache and
/// opening a SCRAM session) never gets a credential that expires mid-handshake.
const CACHE_REFRESH_BUFFER: Duration = Duration::from_secs(60);

/// Default TTL for credentials minted for in-product use (SQL IDE, agentic
/// queries, `airhouse_managed`). Long enough to amortise the mint cost
/// across an interactive session, short enough that a leaked credential
/// expires before any human can reuse it.
pub const DEFAULT_INTERNAL_TTL: Duration = Duration::from_secs(900);

/// Default TTL for tokens shown to a user for paste-into-psql use. Capped
/// by the airhouse system-wide 24h ceiling.
pub const DEFAULT_EXTERNAL_TTL: Duration = Duration::from_secs(86_400);

const RATE_LIMIT_BACKOFFS: &[Duration] = &[
    Duration::from_millis(100),
    Duration::from_millis(500),
    Duration::from_secs(2),
];

#[derive(Debug, Error)]
pub enum BrokerError {
    #[error("airhouse tenant for workspace {0} not found")]
    TenantNotFound(Uuid),
    #[error(
        "airhouse tenant for workspace {0} has no service account; \
         re-run TenantProvisioner::provision to back-fill"
    )]
    TenantHasNoServiceAccount(Uuid),
    #[error("could not decrypt SA bearer for workspace {0}: {1}")]
    Crypto(Uuid, String),
    #[error("airhouse mint rate limit exceeded after {0} retries")]
    RateLimitExceeded(usize),
    /// A read-only credential was asked for and Airhouse did not echo the
    /// claim: it predates read-only credentials (#256), so the credential it
    /// minted is an ordinary Reader. It is revoked, not used.
    #[error(
        "this Airhouse does not mint read-only credentials (it predates airhouse #256), so \
         react cannot query it yet"
    )]
    ReadOnlyUnsupported,
    /// A read-only credential may only be a Reader.
    #[error("a read-only airhouse credential must be a Reader, not {0}")]
    ReadOnlyRole(String),
    #[error("database error: {0}")]
    Db(#[from] sea_orm::DbErr),
    #[error("airhouse error: {0}")]
    Airhouse(#[from] AirhouseError),
    /// A preview asked for a credential it may not have (a schema outside its
    /// namespace, an empty Writer scope, an Admin). Nothing was minted.
    #[error("refused to mint a preview credential: {0}")]
    PreviewScope(String),
    /// Airhouse minted a Writer without confining it to exactly the schemas
    /// asked for. An Airhouse older than 0.1.49 ignores `write_schemas` and
    /// hands back a tenant-wide Writer; the credential is revoked, not used.
    #[error(
        "Airhouse did not confine this preview Writer to {asked:?} (echoed {echoed:?}); it \
         predates scoped credentials (airhouse 0.1.49), so preview writes stay held until it \
         is upgraded"
    )]
    UnscopedWriter {
        asked: Vec<String>,
        echoed: Option<Vec<String>>,
    },
    /// This deployment's Airhouse does not scope Writers: `GET
    /// /admin/v1/capabilities` has no `mint.write_schemas` (older than 0.1.49).
    /// A preview Writer is refused before anything is minted.
    #[error(
        "this Airhouse cannot confine a Writer to named schemas (it predates airhouse 0.1.49's \
         write_schemas), so preview writes stay held until it is upgraded"
    )]
    ScopedWritersUnsupported,
    /// `GET /admin/v1/capabilities` did not answer in time. Not an answer:
    /// nothing is kept, and the next preview Writer mint asks again.
    #[error(
        "Airhouse did not say within {0:?} whether it can confine a Writer to named schemas \
         (GET /admin/v1/capabilities), so preview writes stay held"
    )]
    CapabilitiesUnanswered(Duration),
}

impl From<BrokerError> for OxyError {
    fn from(value: BrokerError) -> Self {
        OxyError::DBError(value.to_string())
    }
}

/// Identity that the minted credential will be audited under.
///
/// Subjects are stored verbatim in `cp_users.subject` on the airhouse side,
/// so they need to be opaque-ish (we hand the raw oxy `users.id` UUID for
/// real users, never email). System-side operations carry a
/// `system:workspace:<uuid>:<purpose>` prefix so audit queries can segment.
#[derive(Debug, Clone)]
pub enum BrokerSubject {
    User(Uuid),
    System {
        workspace_id: Uuid,
        purpose: SystemPurpose,
    },
    /// A custom app writing its own facts, whoever invoked it. Audited as
    /// `system:workspace:<uuid>:app:<slug>`. A Writer mint for this subject
    /// asks Airhouse to confine the credential to `schema`; see
    /// [`AirhouseTokenBroker::mint_for_app`].
    App {
        workspace_id: Uuid,
        app_slug: String,
        schema: String,
    },
    /// A workspace preview: reads anything its role can, writes only its own
    /// schemas (`preview_<key>__<live schema>`). Audited as
    /// `system:workspace:<uuid>:preview:<key>`. Every mint for it is checked
    /// against the key, and a Writer is refused unless Airhouse echoes exactly
    /// `schemas`; see [`AirhouseTokenBroker::mint_for_preview`]. A
    /// `read_only` one is a Reader that asks for the `read_only` claim and is
    /// refused unless Airhouse echoes it, as a [`SystemPurpose::ReadOnlyQuery`]
    /// is; see [`AirhouseTokenBroker::mint_read_only_for_preview`].
    #[cfg(feature = "preview-sql")]
    Preview {
        workspace_id: Uuid,
        preview_key: String,
        schemas: Vec<String>,
        read_only: bool,
    },
}

/// Reason a system-issued credential is needed. Embedded in the audit
/// subject so `purpose=scheduler` queries can be filtered apart from
/// `purpose=crawler`. New variants land here as they appear in callers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SystemPurpose {
    Scheduler,
    SchemaCrawler,
    AgenticBackground,
    /// Edge box ingest path — high-volume camera_events / *_health writes
    /// from `oxy-cameras`. Sits in the audit log as `purpose=edge-ingest`.
    EdgeIngest,
    /// Operator UI reading compliance reports for the cameras Compliance
    /// tab. Distinct from `EdgeIngest` so the audit log can filter
    /// human-driven SELECTs out of the bulk write traffic, and so the
    /// broker mints them as Reader (least privilege).
    ComplianceReportsRead,
    /// Workspace previews reading the live tables a branch's `.airway.yml`
    /// change lands on (`information_schema.columns`), to tell staff whether
    /// the change is additive before it merges. Always minted as Reader: a
    /// preview never writes production.
    Preview,
    /// Workspace previews creating and dropping their own schemas
    /// (`preview_<key>__<live schema>`): a Writer that sends only the fixed
    /// `CREATE SCHEMA` / `DROP SCHEMA` / `DROP TABLE|VIEW` statements
    /// `server::previews::ddl` builds, from names a registry row vouches for.
    /// Its own audit segment, so a TTL drop never reads as a preview's reads.
    PreviewDdl,
    /// The custom-app usage drain appending page-view and beacon facts to the
    /// workspace's `oxy_custom_app_usage` table (a Writer; the table's DDL runs
    /// as Admin under the same purpose). Its own audit segment, so the volume
    /// of usage appends never reads as edge ingest.
    UsageIngest,
    /// The Activity tab and the weekly usage report reading
    /// `oxy_custom_app_usage` back once a workspace's history is copied
    /// (`oxy_custom_apps::usage_reads`). Always a Reader, and its own audit
    /// segment so a person opening the tab never reads as the drain's writes.
    UsageRead,
    /// Loading an uploaded CSV or Parquet file, or the demo dataset, into a
    /// table (`crate::import`). An Admin: DuckLake refuses `CREATE TABLE` to
    /// a Writer. Its own audit segment, so an onboarding upload never reads
    /// as an app's or a pipeline's writes.
    FileImport,
    /// A person's query on the **shared, role-keyed** query pool
    /// (`project_ctx::airhouse_pool_key`). Minted for the role, not the
    /// caller, for the same reason [`BrokerSubject::App`] is minted for the
    /// app: one live connection serves every requester at that role, so no
    /// single requester's identity can honestly be stamped on it.
    ///
    /// The role is still the **requester's** effective workspace role, so this
    /// grants no more than a per-user mint would, and the oxy layer remains
    /// what authorizes the person (`server::authz`), which is also where the
    /// individual is recorded. Using [`Self::as_str`] the audit row reads
    /// `system:workspace:<uuid>:shared-query`, which is coarse but true — the
    /// alternative is a row naming whichever user happened to open the
    /// connection, which is false.
    SharedQuery,
    /// The app events table tracker reading a watched table's DuckLake
    /// snapshots (`table_changes`, the snapshot catalog and the table's
    /// columns). Always a Reader, and its own audit segment so a sweep's
    /// reads never read as a person's or an app's.
    TableWatch,
    /// Copying app events into the workspace's `oxy_event_log` schema, and
    /// pruning it (a Writer; the schema's DDL runs as Admin under the same
    /// purpose). Its own audit segment.
    EventLog,
    /// A react run's queries: model-written SQL that must not write. Always a
    /// Reader with the `read_only` claim, which Airhouse enforces on every
    /// statement (#256), and the `shared_session` claim, because its
    /// connection is pooled. Refused unless Airhouse echoes `read_only`
    /// ([`AirhouseTokenBroker::mint_read_only`]).
    ReadOnlyQuery,
    /// The OLTP change stream relay shipping a store's captured changes into
    /// the workspace's `oltp_<writer>` schemas: DDL runs as Admin and rows as
    /// Writer, each on its own dedicated connection under this purpose. Its own
    /// audit segment, so the relay's writes never read as an app's or the
    /// event log's.
    OltpChanges,
}

impl SystemPurpose {
    pub fn as_str(&self) -> &'static str {
        match self {
            SystemPurpose::Scheduler => "scheduler",
            SystemPurpose::SchemaCrawler => "crawler",
            SystemPurpose::AgenticBackground => "agentic-bg",
            SystemPurpose::EdgeIngest => "edge-ingest",
            SystemPurpose::ComplianceReportsRead => "compliance-reports-read",
            SystemPurpose::Preview => "preview",
            SystemPurpose::PreviewDdl => "preview-ddl",
            SystemPurpose::UsageIngest => "custom-app-usage",
            SystemPurpose::UsageRead
            | SystemPurpose::FileImport
            | SystemPurpose::SharedQuery
            | SystemPurpose::TableWatch
            | SystemPurpose::EventLog
            | SystemPurpose::ReadOnlyQuery
            | SystemPurpose::OltpChanges => self.as_str_tail(),
        }
    }

    /// The second half of [`Self::as_str`], split out to keep each match
    /// small. Every variant is still named, so adding one is a compile error
    /// in whichever half it belongs to.
    fn as_str_tail(&self) -> &'static str {
        match self {
            SystemPurpose::UsageRead => "custom-app-usage-read",
            SystemPurpose::FileImport => "file-import",
            SystemPurpose::SharedQuery => "shared-query",
            SystemPurpose::TableWatch => "table-watch",
            SystemPurpose::EventLog => "event-log",
            SystemPurpose::ReadOnlyQuery => "read-only-query",
            SystemPurpose::OltpChanges => "oltp-changes",
            SystemPurpose::Scheduler
            | SystemPurpose::SchemaCrawler
            | SystemPurpose::AgenticBackground
            | SystemPurpose::EdgeIngest
            | SystemPurpose::ComplianceReportsRead
            | SystemPurpose::Preview
            | SystemPurpose::PreviewDdl
            | SystemPurpose::UsageIngest => self.as_str(),
        }
    }
}

impl BrokerSubject {
    /// Render the subject string airhouse will store on the audit row.
    pub fn audit_subject(&self) -> String {
        match self {
            BrokerSubject::User(uid) => uid.to_string(),
            BrokerSubject::System {
                workspace_id,
                purpose,
            } => {
                format!("system:workspace:{workspace_id}:{}", purpose.as_str())
            }
            BrokerSubject::App {
                workspace_id,
                app_slug,
                ..
            } => format!("system:workspace:{workspace_id}:app:{app_slug}"),
            #[cfg(feature = "preview-sql")]
            BrokerSubject::Preview {
                workspace_id,
                preview_key,
                ..
            } => format!("system:workspace:{workspace_id}:preview:{preview_key}"),
        }
    }

    /// The schemas a mint for this subject asks Airhouse to confine writes to.
    /// Only an app's or a preview's Writer credential is scoped: Airhouse
    /// refuses a scope on any other role, and a Reader has nothing to confine.
    fn write_schemas(&self, role: UserRole) -> Option<Vec<String>> {
        match (self, role) {
            (BrokerSubject::App { schema, .. }, UserRole::Writer) => Some(vec![schema.clone()]),
            #[cfg(feature = "preview-sql")]
            (BrokerSubject::Preview { schemas, .. }, UserRole::Writer) => Some(schemas.clone()),
            _ => None,
        }
    }

    /// Whether a mint for this subject tells Airhouse the credential's
    /// connection is shared between requesters (the `shared_session` claim).
    /// Only [`SystemPurpose::SharedQuery`] is: its one connection serves every
    /// requester at a role, so Airhouse refuses anything that would leave
    /// session state for the next one. Every other subject is one requester's.
    fn shared_session(&self) -> bool {
        matches!(
            self,
            BrokerSubject::System {
                purpose: SystemPurpose::SharedQuery | SystemPurpose::ReadOnlyQuery,
                ..
            }
        )
    }

    /// Whether a mint for this subject asks for the `read_only` claim:
    /// [`SystemPurpose::ReadOnlyQuery`] (a react run's queries) and a
    /// read-only preview Reader (a staff dry run's agent steps).
    fn read_only(&self) -> bool {
        match self {
            BrokerSubject::System {
                purpose: SystemPurpose::ReadOnlyQuery,
                ..
            } => true,
            #[cfg(feature = "preview-sql")]
            BrokerSubject::Preview { read_only, .. } => *read_only,
            _ => false,
        }
    }

    /// Whether a mint for this subject asks Airhouse to answer every read
    /// fresh (the `uncached_reads` claim). Only [`SystemPurpose::TableWatch`]
    /// does: it polls for new snapshots, and a pod's result cache hides a
    /// commit made through another pod until the entry expires.
    fn uncached_reads(&self) -> bool {
        matches!(
            self,
            BrokerSubject::System {
                purpose: SystemPurpose::TableWatch,
                ..
            }
        )
    }

    fn workspace_id(&self) -> Option<Uuid> {
        match self {
            BrokerSubject::User(_) => None,
            BrokerSubject::System { workspace_id, .. }
            | BrokerSubject::App { workspace_id, .. } => Some(*workspace_id),
            #[cfg(feature = "preview-sql")]
            BrokerSubject::Preview { workspace_id, .. } => Some(*workspace_id),
        }
    }
}

/// Map an oxy workspace role to the airhouse role that should be used when
/// minting on behalf of that user. Mirrors the existing
/// `UserProvisioner::map_role` (Owner→admin, Admin→writer, Member→reader)
/// but operates on `WorkspaceRole` so callers downstream of
/// `EffectiveWorkspaceRole` can look it up directly.
pub fn airhouse_role_for(role: WorkspaceRole) -> UserRole {
    match role {
        WorkspaceRole::Owner => UserRole::Admin,
        WorkspaceRole::Admin => UserRole::Writer,
        WorkspaceRole::Member => UserRole::Reader,
        WorkspaceRole::Viewer => UserRole::Reader,
    }
}

/// The cache entry a mint for `subject` reads and fills.
///
/// The subject may carry its own workspace_id (system subjects do; user
/// subjects don't) — that field is informational only. The cache key
/// intentionally uses the `workspace_id` parameter, never `subject.workspace_id()`,
/// so the same user across two workspaces hashes to two distinct entries.
///
/// An app's mint is keyed by its **scope** too. Its audit subject names the app
/// alone, but a Writer minted for `app_x` and one minted for staging's sibling
/// `app_x__staging` are different credentials: sharing one entry would hand a
/// staging write production's scope, or production a credential confined to
/// staging's schema.
///
/// A scoped credential's key also names its scope (`write_schemas`), so two
/// differently scoped credentials — an app's or a preview's Writer — never
/// share an entry.
///
/// A preview's read-only Reader is audited as the preview, like its plain
/// Reader, but is a different credential: its key ends `#read_only`, so a
/// plain Reader is never handed out where the claim was asked for, nor the
/// reverse. The key still starts `…:preview:<key>`, so
/// `forget_preview_credentials` drops it with the rest.
fn cache_key(workspace_id: Uuid, subject: &BrokerSubject, role: UserRole) -> CacheKey {
    let audited = subject.audit_subject();
    let scoped = match subject.write_schemas(role) {
        Some(schemas) => format!("{audited}|{}", schemas.join(",")),
        None => audited,
    };
    let keyed = match subject {
        BrokerSubject::App { schema, .. } => format!("{scoped}#schema={schema}"),
        #[cfg(feature = "preview-sql")]
        BrokerSubject::Preview {
            read_only: true, ..
        } => format!("{scoped}#read_only"),
        _ => scoped,
    };
    (workspace_id, keyed, role)
}

#[derive(Debug, Clone)]
struct CacheEntry {
    cred: EphemeralCredential,
}

impl CacheEntry {
    fn is_fresh(&self, now: DateTime<Utc>) -> bool {
        let buffer = chrono::Duration::from_std(CACHE_REFRESH_BUFFER)
            .unwrap_or_else(|_| chrono::Duration::seconds(60));
        self.cred.expires_at > now + buffer
    }
}

type CacheKey = (Uuid, String, UserRole);
type SharedCache = Arc<RwLock<HashMap<CacheKey, CacheEntry>>>;

/// SA-backed credential broker. Single shared instance per process; obtain
/// via [`crate::token_broker`].
pub struct AirhouseTokenBroker {
    client: AirhouseAdminClient,
    /// Where the tenant row is read from and its bearer opened.
    platform: SharedPlatformDb,
    cache: SharedCache,
    /// Whether this deployment's Airhouse scopes Writers (`preview`).
    #[cfg(feature = "preview-sql")]
    scoped_writers: preview::ScopedWriters,
    /// When Airhouse last ignored the `read_only` claim (`read_only`).
    read_only_refused: read_only::ReadOnlyRefused,
}

impl AirhouseTokenBroker {
    /// `platform` is the platform database the tenant rows are read from and
    /// the master key their bearers are opened with; [`crate::token_broker`]
    /// passes [`crate::platform::InstalledPlatformDb`].
    pub fn new(client: AirhouseAdminClient, platform: SharedPlatformDb) -> Self {
        Self {
            client,
            platform,
            cache: Arc::new(RwLock::new(HashMap::new())),
            #[cfg(feature = "preview-sql")]
            scoped_writers: preview::ScopedWriters::default(),
            read_only_refused: read_only::ReadOnlyRefused::default(),
        }
    }

    /// Mint a credential on behalf of a real oxy user. The audit subject is
    /// the user's UUID; the role is whatever the caller's role-mapping
    /// returns from [`airhouse_role_for`].
    #[instrument(skip(self), fields(workspace_id = %workspace_id, subject = %oxy_user_id))]
    pub async fn mint_for_user(
        &self,
        workspace_id: Uuid,
        oxy_user_id: Uuid,
        role: UserRole,
        ttl: Duration,
    ) -> Result<EphemeralCredential, BrokerError> {
        self.mint(workspace_id, BrokerSubject::User(oxy_user_id), role, ttl)
            .await
    }

    /// Mint a credential for a background path (scheduler, schema crawl,
    /// agentic background runs). The audit subject is
    /// `system:workspace:<uuid>:<purpose>`.
    #[instrument(skip(self), fields(workspace_id = %workspace_id, purpose = ?purpose))]
    pub async fn mint_for_system(
        &self,
        workspace_id: Uuid,
        purpose: SystemPurpose,
        role: UserRole,
        ttl: Duration,
    ) -> Result<EphemeralCredential, BrokerError> {
        self.mint(
            workspace_id,
            BrokerSubject::System {
                workspace_id,
                purpose,
            },
            role,
            ttl,
        )
        .await
    }

    /// Mint a credential for a custom app to write its own facts in `schema`.
    ///
    /// Minted for the app, not the caller: a scheduled run and a Member's click
    /// write the same way, the stance `ctx.oltp` takes. A `Writer` mint asks
    /// Airhouse for `write_schemas: [schema]`. An Airhouse that supports it
    /// echoes the scope back in [`EphemeralCredential::write_schemas`]; an older
    /// one ignores the field and returns a tenant-wide Writer, which the caller
    /// must treat as unscoped — the Oxy host's `sql_rules` check is then the
    /// only fence.
    #[instrument(skip(self), fields(workspace_id = %workspace_id, app = %app_slug))]
    pub async fn mint_for_app(
        &self,
        workspace_id: Uuid,
        app_slug: &str,
        schema: &str,
        role: UserRole,
        ttl: Duration,
    ) -> Result<EphemeralCredential, BrokerError> {
        self.mint(
            workspace_id,
            BrokerSubject::App {
                workspace_id,
                app_slug: app_slug.to_string(),
                schema: schema.to_string(),
            },
            role,
            ttl,
        )
        .await
    }

    /// Drop any cached credential for the `(workspace_id, subject, role)` key
    /// and mint fresh. Use this from a connector's auth-failure path: SCRAM
    /// returned `28P01`, evict the cache entry that produced it, mint once
    /// more, retry SCRAM exactly once.
    #[instrument(skip(self), fields(workspace_id = %workspace_id))]
    pub async fn evict_and_remint(
        &self,
        workspace_id: Uuid,
        subject: BrokerSubject,
        role: UserRole,
        ttl: Duration,
    ) -> Result<EphemeralCredential, BrokerError> {
        let key = self.cache_key(workspace_id, &subject, role);
        self.cache.write().await.remove(&key);
        self.mint(workspace_id, subject, role, ttl).await
    }

    /// Drop the cached entry without minting. Useful when a workspace member
    /// is removed and we want to invalidate any in-memory credential they
    /// might still have.
    pub async fn evict(&self, workspace_id: Uuid, subject: &BrokerSubject, role: UserRole) {
        let key = self.cache_key(workspace_id, subject, role);
        self.cache.write().await.remove(&key);
    }

    /// Evict every cached credential for `oxy_user_id` in `workspace_id`,
    /// across all three airhouse roles. Sweeps the cache once rather than
    /// taking the write lock three times.
    ///
    /// Best-effort defense-in-depth for the "member was removed from the
    /// org" path: outstanding airhouse-side ephemerals will expire on
    /// their own (24h max), but evicting drops anything still warm in
    /// this process so the user can't pull the same token from a fresh
    /// tab.
    pub async fn evict_user_across_roles(&self, workspace_id: Uuid, oxy_user_id: Uuid) {
        let subject = BrokerSubject::User(oxy_user_id).audit_subject();
        let mut cache = self.cache.write().await;
        for role in [UserRole::Reader, UserRole::Writer, UserRole::Admin] {
            cache.remove(&(workspace_id, subject.clone(), role));
        }
    }

    /// Evict cached credentials AND remotely revoke them on airhouse for
    /// `oxy_user_id` in `workspace_id`. Use this on role changes / member
    /// removal where the OLD credential must stop working immediately —
    /// plain [`Self::evict_user_across_roles`] only drops in-process state
    /// and the underlying ephemeral keeps authenticating until its TTL
    /// expires (24h ceiling).
    ///
    /// Only revokes credentials we still have in the cache. Older mints
    /// that have rotated out of the cache are not enumerated; closing that
    /// gap requires either a list endpoint on airhouse or local mint-row
    /// tracking, both currently out of scope.
    ///
    /// Best-effort: revocation failures (network blip, airhouse down) are
    /// logged at WARN and do not propagate. The caller is typically a
    /// role-mutation HTTP handler that must not fail the user's request
    /// because the upstream revoke endpoint blinked.
    pub async fn revoke_user_across_roles(&self, workspace_id: Uuid, oxy_user_id: Uuid) {
        let subject = BrokerSubject::User(oxy_user_id).audit_subject();

        // Drain cache entries first (single write-lock acquisition) so
        // concurrent callers see "no credential" while we revoke.
        let mut to_revoke: Vec<String> = Vec::new();
        {
            let mut cache = self.cache.write().await;
            for role in [UserRole::Reader, UserRole::Writer, UserRole::Admin] {
                if let Some(entry) = cache.remove(&(workspace_id, subject.clone(), role)) {
                    to_revoke.push(entry.cred.username);
                }
            }
        }

        for username in to_revoke {
            match self.revoke_user_token(workspace_id, &username).await {
                Ok(_) => {}
                Err(e) => {
                    warn!(
                        workspace_id = %workspace_id,
                        user_id = %oxy_user_id,
                        username = %username,
                        "airhouse credential revoke failed during role/member change: {e}"
                    );
                }
            }
        }
    }

    /// Revoke a single ephemeral credential remotely (the airhouse-side
    /// row in `cp_users`). Authenticated as the per-tenant SA that issued
    /// the credential — Airhouse rejects cross-SA revocations with 403.
    /// Returns `Ok(true)` on success, `Ok(false)` if the credential never
    /// existed or was already revoked.
    ///
    /// Use cases: a user clicks "Revoke this token" in the UI after they
    /// realised they pasted it somewhere public; org-admin tooling that
    /// kills outstanding sessions for a removed member.
    #[instrument(skip(self), fields(workspace_id = %workspace_id, username = %username))]
    pub async fn revoke_user_token(
        &self,
        workspace_id: Uuid,
        username: &str,
    ) -> Result<bool, BrokerError> {
        let TenantSecret {
            tenant_id,
            sa_bearer,
        } = self.load_tenant_secret(workspace_id).await?;
        let revoked = self
            .client
            .revoke_token(&tenant_id, username, TokenAuth::ServiceAccount(&sa_bearer))
            .await?;
        if revoked {
            info!(
                workspace_id = %workspace_id,
                tenant_id = %tenant_id,
                username = %username,
                "revoked airhouse ephemeral credential"
            );
        }
        Ok(revoked)
    }

    fn cache_key(&self, workspace_id: Uuid, subject: &BrokerSubject, role: UserRole) -> CacheKey {
        cache_key(workspace_id, subject, role)
    }

    /// Mint (or reuse) a credential for `subject`. A preview's mint is checked
    /// before and after (`preview::mint_preview`), whichever entry point
    /// built the subject.
    async fn mint(
        &self,
        workspace_id: Uuid,
        subject: BrokerSubject,
        role: UserRole,
        ttl: Duration,
    ) -> Result<EphemeralCredential, BrokerError> {
        #[cfg(feature = "preview-sql")]
        if matches!(subject, BrokerSubject::Preview { .. }) {
            return self.mint_preview(workspace_id, &subject, role, ttl).await;
        }
        if subject.read_only() {
            // Every read-only mint checks the echo, whichever entry built it.
            return self
                .mint_read_only_checked(workspace_id, &subject, role, ttl)
                .await;
        }
        self.mint_or_cached(workspace_id, &subject, role, ttl).await
    }

    async fn mint_or_cached(
        &self,
        workspace_id: Uuid,
        subject: &BrokerSubject,
        role: UserRole,
        ttl: Duration,
    ) -> Result<EphemeralCredential, BrokerError> {
        let key = self.cache_key(workspace_id, subject, role);

        // Fast path: cache hit.
        {
            let read = self.cache.read().await;
            if let Some(entry) = read.get(&key)
                && entry.is_fresh(Utc::now())
            {
                return Ok(entry.cred.clone());
            }
        }

        // Slow path: load tenant + SA, mint, cache.
        let TenantSecret {
            tenant_id,
            sa_bearer,
        } = self.load_tenant_secret(workspace_id).await?;
        let cred = self
            .mint_with_retry(&tenant_id, &sa_bearer, subject, role, ttl)
            .await?;

        info!(
            workspace_id = %workspace_id,
            tenant_id = %tenant_id,
            subject = %subject.audit_subject(),
            role = %role.as_str(),
            ttl_secs = ttl.as_secs(),
            expires_at = %cred.expires_at,
            "minted airhouse ephemeral credential"
        );

        self.cache
            .write()
            .await
            .insert(key, CacheEntry { cred: cred.clone() });
        Ok(cred)
    }

    async fn mint_with_retry(
        &self,
        tenant_id: &str,
        sa_bearer: &str,
        subject: &BrokerSubject,
        role: UserRole,
        ttl: Duration,
    ) -> Result<EphemeralCredential, BrokerError> {
        let ttl_secs = ttl.as_secs().min(i32::MAX as u64) as i32;
        let subject_str = subject.audit_subject();
        let write_schemas = subject.write_schemas(role);
        let shared_session = subject.shared_session();
        let uncached_reads = subject.uncached_reads();
        let claims = MintClaims {
            write_schemas: write_schemas.as_deref(),
            shared_session,
            uncached_reads,
            read_only: subject.read_only(),
        };

        let mut attempt = 0;
        loop {
            match self
                .client
                .mint_token(tenant_id, sa_bearer, &subject_str, role, ttl_secs, claims)
                .await
            {
                Ok(cred) => {
                    // An Airhouse older than the claim ignores it and does not
                    // echo it. The client-side check on the pooled connector
                    // (`AirhouseConnector::shared_session`) still holds, so
                    // this is worth knowing, not worth refusing.
                    if shared_session && !cred.shared_session {
                        warn!(
                            tenant_id = %tenant_id,
                            "airhouse ignored the shared_session claim; only the client-side \
                             session-state check applies to this pooled credential"
                        );
                    }
                    // Without it, a table watch still works, but a commit made
                    // through another Airhouse pod can reach it up to that
                    // pod's cache TTL late.
                    if uncached_reads && !cred.uncached_reads {
                        warn!(
                            tenant_id = %tenant_id,
                            "airhouse ignored the uncached_reads claim; this credential's reads \
                             may be served from a pod's result cache"
                        );
                    }
                    return Ok(cred);
                }
                Err(AirhouseError::RateLimited(msg)) => {
                    if attempt >= RATE_LIMIT_BACKOFFS.len() {
                        warn!(
                            tenant_id = %tenant_id,
                            attempts = attempt + 1,
                            "airhouse mint hit rate-limit ceiling: {msg}"
                        );
                        return Err(BrokerError::RateLimitExceeded(attempt));
                    }
                    let delay = jittered(RATE_LIMIT_BACKOFFS[attempt]);
                    warn!(
                        tenant_id = %tenant_id,
                        attempt = attempt + 1,
                        delay_ms = delay.as_millis() as u64,
                        "airhouse mint rate-limited; backing off"
                    );
                    tokio::time::sleep(delay).await;
                    attempt += 1;
                }
                Err(e) => return Err(e.into()),
            }
        }
    }

    async fn load_tenant_secret(&self, workspace_id: Uuid) -> Result<TenantSecret, BrokerError> {
        let conn = PlatformDb::connect(&*self.platform).await.map_err(|e| {
            BrokerError::Db(sea_orm::DbErr::Custom(format!(
                "failed to open oxy DB connection: {e}"
            )))
        })?;
        let row = AirhouseTenants::find()
            .filter(airhouse_tenants::Column::WorkspaceId.eq(workspace_id))
            .one(&conn)
            .await?
            .ok_or(BrokerError::TenantNotFound(workspace_id))?;

        let bearer_ciphertext = row
            .bearer_ciphertext
            .ok_or(BrokerError::TenantHasNoServiceAccount(workspace_id))?;
        // Opened as the workspace asked for: a bound bearer copied onto another
        // workspace's row does not open (review gap G16).
        let bearer_bytes = binding::open(
            &*self.platform,
            &Binding::airhouse_bearer(workspace_id),
            &bearer_ciphertext,
        )
        .map_err(|e| BrokerError::Crypto(workspace_id, e.to_string()))?;
        let sa_bearer = String::from_utf8(bearer_bytes)
            .map_err(|e| BrokerError::Crypto(workspace_id, format!("non-utf8 bearer: {e}")))?;

        Ok(TenantSecret {
            tenant_id: row.airhouse_tenant_id,
            sa_bearer,
        })
    }
}

struct TenantSecret {
    tenant_id: String,
    sa_bearer: String,
}

/// Add ±20% jitter so retries from N parallel callers don't synchronise
/// on the next allowed mint slot.
fn jittered(base: Duration) -> Duration {
    let base_ms = base.as_millis() as i64;
    let jitter_range = (base_ms / 5).max(1);
    let mut rng = rand::rng();
    let delta: i64 = rng.random_range(-jitter_range..=jitter_range);
    Duration::from_millis(((base_ms + delta).max(0)) as u64)
}

#[cfg(test)]
mod tests;
