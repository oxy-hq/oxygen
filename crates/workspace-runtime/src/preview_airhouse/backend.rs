//! Where the preview Airhouse connector gets a connection for a batch: the S5
//! port. Production mints preview credentials and pools them
//! ([`AirhouseBackend`]); tests hand out a fake, and a later slice a DuckDB
//! stand-in.

use std::sync::Arc;

use agentic_connector::{ConnectorError, DatabaseConnector};
use airhouse::preview_sql::PreviewNamespace;
use airhouse::{AirhouseConnector, UserRole};
use async_trait::async_trait;
use oxy_shared::errors::OxyError;
use uuid::Uuid;

use crate::airhouse_pool::ceiling::PoolCeiling;
use crate::airhouse_pool::{self, PREVIEW_KEY_PREFIX};

/// The credential a batch runs on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Scope {
    /// A Reader: the batch writes nothing.
    Reader,
    /// A Reader Airhouse confirmed may only read (the `read_only` claim,
    /// echoed): the reads react sends through `execute_query_read_only` in a
    /// staff dry run. Never a write and never a transaction: the connector
    /// refuses both before it asks for one.
    ReadOnly,
    /// A Writer confined to these preview schemas: sorted, never empty.
    Writer(Vec<String>),
}

/// How a batch uses its connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Use {
    /// No transaction: each statement commits on its own, so the connection
    /// is shared with every other caller of the same identity, as the rest of
    /// the Airhouse pool is. Reads and streams never wait on one another.
    Shared,
    /// A `BEGIN … COMMIT`: the connection is held for the batch alone, from
    /// identities nothing but transactions use, so no one else's statement
    /// lands inside the transaction.
    Transaction,
}

/// What keeps a [`Use::Transaction`] lease's connection exclusive.
pub trait Hold: Send + Sync {
    /// The connection may still be inside a transaction: never hand it out
    /// again.
    fn poison(&mut self);
}

/// The connection a batch runs on. For [`Use::Transaction`], nobody else is
/// handed it until this drops.
pub struct Lease {
    conn: Arc<dyn DatabaseConnector>,
    hold: Option<Box<dyn Hold>>,
}

impl Lease {
    /// A shared connection: nothing to hold, nothing to poison.
    pub fn new(conn: Arc<dyn DatabaseConnector>) -> Self {
        Self { conn, hold: None }
    }

    /// A connection kept exclusive by `hold` (a pool slot's guard, say) until
    /// the lease drops.
    pub fn held(conn: Arc<dyn DatabaseConnector>, hold: impl Hold + 'static) -> Self {
        Self {
            conn,
            hold: Some(Box::new(hold)),
        }
    }

    pub fn connector(&self) -> &dyn DatabaseConnector {
        self.conn.as_ref()
    }

    /// Never hand this connection out again (a no-op for a shared one, which
    /// never carries a transaction).
    pub fn poison(&mut self) {
        if let Some(hold) = self.hold.as_mut() {
            hold.poison();
        }
    }
}

impl Hold for airhouse_pool::ExclusiveLease {
    fn poison(&mut self) {
        airhouse_pool::ExclusiveLease::poison(self);
    }
}

#[async_trait]
pub trait PreviewAirhouseBackend: Send + Sync {
    /// A connection for one batch on `scope`, used as `usage` says.
    async fn checkout(&self, scope: &Scope, usage: Use) -> Result<Lease, ConnectorError>;
}

/// The workspace's Airhouse: a Reader or a read-only Reader on the analytics
/// endpoint, or a Writer on the primary one, each minted for the preview
/// (`AirhouseTokenBroker::mint_for_preview`, which refuses a Writer Airhouse
/// did not confine to the asked-for schemas;
/// `AirhouseTokenBroker::mint_read_only_for_preview`, which refuses a Reader
/// without the `read_only` echo) and pooled per identity.
pub struct AirhouseBackend {
    workspace_id: Uuid,
    ns: PreviewNamespace,
    /// The process connection budget its connects draw on (depth E10).
    ceiling: PoolCeiling,
}

impl AirhouseBackend {
    pub fn new(workspace_id: Uuid, ns: PreviewNamespace, ceiling: PoolCeiling) -> Self {
        Self {
            workspace_id,
            ns,
            ceiling,
        }
    }

    /// `preview:<workspace>:<key>` for the Reader,
    /// `preview:ro:<workspace>:<key>` for the read-only Reader,
    /// `preview:<workspace>:<key>:<schema>[,<schema>…]` for a Writer; a
    /// transaction's are `preview:tx:…`, so they are never shared.
    pub(super) fn pool_key(&self, scope: &Scope, usage: Use) -> String {
        let tx = match usage {
            Use::Shared => "",
            Use::Transaction => "tx:",
        };
        let ro = match scope {
            Scope::ReadOnly => "ro:",
            Scope::Reader | Scope::Writer(_) => "",
        };
        let base = format!(
            "{PREVIEW_KEY_PREFIX}{tx}{ro}{}:{}",
            self.workspace_id,
            self.ns.key()
        );
        match scope {
            Scope::Reader | Scope::ReadOnly => base,
            Scope::Writer(schemas) => format!("{base}:{}", schemas.join(",")),
        }
    }
}

#[async_trait]
impl PreviewAirhouseBackend for AirhouseBackend {
    async fn checkout(&self, scope: &Scope, usage: Use) -> Result<Lease, ConnectorError> {
        let (workspace_id, ns, owned) = (self.workspace_id, self.ns.clone(), scope.clone());
        let key = self.pool_key(scope, usage);
        let logged = key.clone();
        let ceiling = self.ceiling;
        let build = || async move { connect(workspace_id, &ns, &owned, &logged, ceiling).await };
        let lease = match usage {
            Use::Shared => airhouse_pool::get_or_build(key, build)
                .await
                .map(Lease::new),
            Use::Transaction => airhouse_pool::checkout_exclusive(key, build)
                .await
                .map(|held| Lease::held(Arc::clone(held.connector()), held)),
        };
        lease.map_err(|e| ConnectorError::ConnectionError(e.to_string()))
    }
}

/// Which wire endpoint a scope's connection opens on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Endpoint {
    /// The analytics pool, or the primary where there is none: reads.
    Analytics,
    /// The primary: writes never go to the analytics pool.
    Primary,
}

/// How a scope's credential is minted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mint<'a> {
    /// `AirhouseTokenBroker::mint_for_preview` at `role`, confined to
    /// `schemas` (none for a Reader).
    Preview {
        role: UserRole,
        schemas: &'a [String],
    },
    /// `AirhouseTokenBroker::mint_read_only_for_preview`: refused unless
    /// Airhouse echoes the `read_only` claim, so an Airhouse older than #256
    /// gives no connection, and `read_only_ready` says so.
    ReadOnly,
}

/// Where `scope`'s connection opens and how its credential is minted.
pub(super) fn credential_for(scope: &Scope) -> (Endpoint, Mint<'_>) {
    match scope {
        Scope::Reader => (
            Endpoint::Analytics,
            Mint::Preview {
                role: UserRole::Reader,
                schemas: &[],
            },
        ),
        Scope::ReadOnly => (Endpoint::Analytics, Mint::ReadOnly),
        Scope::Writer(schemas) => (
            Endpoint::Primary,
            Mint::Preview {
                role: UserRole::Writer,
                schemas: schemas.as_slice(),
            },
        ),
    }
}

/// Mint for the preview and open a wire connection ([`credential_for`]).
async fn connect(
    workspace_id: Uuid,
    ns: &PreviewNamespace,
    scope: &Scope,
    pool_key: &str,
    ceiling: PoolCeiling,
) -> Result<Arc<AirhouseConnector>, OxyError> {
    let (endpoint, mint) = credential_for(scope);
    let endpoint = match endpoint {
        Endpoint::Analytics => airhouse::analytics_wire_endpoint().or_else(airhouse::wire_endpoint),
        Endpoint::Primary => airhouse::wire_endpoint(),
    }
    .ok_or_else(|| {
        OxyError::ConfigurationError("Airhouse is not configured on this deployment".into())
    })?;
    let broker = airhouse::token_broker().ok_or_else(|| {
        OxyError::ConfigurationError("the Airhouse token broker is not initialised".into())
    })?;
    let ttl = airhouse::DEFAULT_INTERNAL_TTL;
    let cred = match mint {
        Mint::Preview { role, schemas } => {
            broker
                .mint_for_preview(workspace_id, ns, schemas, role, ttl)
                .await
        }
        Mint::ReadOnly => {
            broker
                .mint_read_only_for_preview(workspace_id, ns, ttl)
                .await
        }
    }
    .map_err(OxyError::from)?;
    // Previews share the deployment's airhouse slots with the analytics path
    // and `ctx.airhouse`, so this connect goes against the same process-wide
    // budget and retries the same `53300` backpressure.
    let conn = airhouse_pool::ceiling::connect_within_budget(pool_key, ceiling, || async {
        AirhouseConnector::new(
            &endpoint.host,
            endpoint.port,
            &cred.username,
            &cred.password,
            &cred.tenant,
        )
        .await
        .map_err(|e| {
            OxyError::DBError(format!(
                "preview Airhouse could not connect to {}:{}: {e}",
                endpoint.host, endpoint.port
            ))
        })
    })
    .await?;
    // Retire ahead of the preview credential's expiry instead of being closed
    // mid-request.
    Ok(Arc::new(conn.credential_expires_at(
        cred.expires_at.timestamp().max(0) as u64,
    )))
}
