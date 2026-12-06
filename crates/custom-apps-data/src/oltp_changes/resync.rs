//! What a resync of an app's OLTP change stream is asked, does and refuses
//! (design §5.5): the route's body, the report and the errors. Down from
//! `oxy-api-custom-apps`' `oltp_changes::resync` in custom-apps split C5-prep,
//! so the staff console calls a resync through the `OltpChangeStatus` port
//! ([`crate::ports::OltpChangeStatus::resync`]) without naming the relay.

use serde::{Deserialize, Serialize};

/// The body of the resync route. Only production has a change stream.
#[derive(Debug, Default, Deserialize)]
pub struct ResyncRequest {
    /// One table; every captured table when absent.
    #[serde(default)]
    pub table: Option<String>,
    /// `production` when absent.
    #[serde(default)]
    pub environment: Option<String>,
}

/// The rows a resync removed from the log, of one table.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct Discarded {
    pub table: String,
    pub rows: i64,
}

/// What a resync did.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct ResyncReport {
    pub writer: String,
    /// The tables a baseline was requested of.
    pub requested: Vec<String>,
    /// The holds removed: a table's name, or `""` for the writer's ceiling hold.
    pub released: Vec<String>,
    pub discarded: Vec<Discarded>,
}

/// Why a resync was refused or failed.
#[derive(Debug, thiserror::Error)]
pub enum ResyncError {
    #[error("the org's oltp_changes flag is off")]
    Off,
    #[error("only production has a change stream, not {0:?}")]
    NotProduction(String),
    #[error("the app has no change capture installed")]
    NoCapture,
    #[error("the table {0:?} is not captured for this app")]
    UnknownTable(String),
    #[error("a generation bump is re-stamping the log; resync after it finishes")]
    Restamping,
    #[error("a generation bump ran since the resync planned; retry")]
    Bumped,
    #[error("{cause} (after discarding {} rows)", discarded.iter().map(|d| d.rows).sum::<i64>())]
    AfterDiscard {
        discarded: Vec<Discarded>,
        cause: String,
    },
    #[error("{0}")]
    Infra(String),
}
