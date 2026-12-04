//! Where the preview Airhouse connector gets a connection for a batch: the S5
//! port. Production mints preview credentials and pools them
//! ([`AirhouseBackend`]); tests hand out a fake, and a later slice a DuckDB
//! stand-in.

use std::sync::Arc;

use crate::{ConnectorError, DatabaseConnector};
use async_trait::async_trait;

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

#[async_trait]
pub trait PreviewAirhouseBackend: Send + Sync {
    /// A connection for one batch on `scope`, used as `usage` says.
    async fn checkout(&self, scope: &Scope, usage: Use) -> Result<Lease, ConnectorError>;
}
