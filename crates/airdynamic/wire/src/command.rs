//! The record command: a forecast Oxygen's own producers hand to Airdynamic as a queued task.
//!
//! Vocabulary only: types, constants and pure functions. The queue routes the command by
//! [`AIRDYNAMIC_RECORD_KIND`]; the executor lives in the Airdynamic surface.

use crate::hash::h128;
use crate::world::Step;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use uuid::Uuid;

/// The `Custom { kind }` task kind a record command is queued under.
pub const AIRDYNAMIC_RECORD_KIND: &str = "airdynamic_record";
/// The most rows one command carries; [`chunk`] splits a longer one.
pub const MAX_COMMAND_ROWS: usize = 1_000;
/// The producer name anomaly monitors record under.
pub const MONITOR_PRODUCER: &str = "anomaly_monitor";

/// The retryable-failure marker the executor puts in an error the queue should retry.
pub const RECORD_RETRYABLE: &str = "airdynamic:retryable";
/// Retries before the queue gives up on a record command.
pub const RECORD_MAX_RETRIES: u32 = 6;
/// The first retry delay, in milliseconds.
pub const RECORD_BACKOFF_INITIAL_MS: u64 = 30_000;
/// The longest retry delay, in milliseconds.
pub const RECORD_BACKOFF_MAX_MS: u64 = 600_000;

/// `At::PeriodStart.local`'s format: local civil time, no offset. Producers write it, the
/// router parses it.
pub const PERIOD_FORMAT: &str = "%Y-%m-%dT%H:%M:%S";

/// The producer name a decision run records under: `decision_<name>`.
pub fn decision_producer(name: &str) -> String {
    format!("decision_{name}")
}

/// One producer's forecast, to record into every world that declares the producer.
///
/// Numbers must be finite: a non-finite `f64` serialises as `null` and fails the task's
/// payload, so a producer drops such a row before queueing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecordCommand {
    pub workspace_id: Uuid,
    /// The producer name a world declares (`MONITOR_PRODUCER`, [`decision_producer`]).
    pub producer: String,
    /// The version of the model that made the forecast, recorded on every row.
    pub model_version: String,
    /// A hash of the producer's configuration, so a changed config reads as a new model.
    pub config_hash: String,
    /// When the forecast was issued, in UTC microseconds since the epoch.
    pub issued_at_us: i64,
    pub grain: CommandGrain,
    pub rows: Vec<CommandRow>,
}

/// The grain the rows' periods are on. A world takes the command only when its grain matches.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CommandGrain {
    pub step: Step,
    /// The IANA zone the periods are local to. `None` matches any stage timezone, so a
    /// producer always sends `Some` of the effective zone.
    pub timezone: Option<String>,
}

/// One forecast row: a series, the entity it is about, a period and a distribution.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CommandRow {
    /// The series (measure) the row forecasts.
    pub series: String,
    /// Must be exactly `{grain.entity: value}` of the world's grain to route; any other shape
    /// is skipped as `no_entity` or `filtered_series`.
    pub dims: BTreeMap<String, String>,
    pub at: At,
    pub dist: Dist,
    /// Overrides the command's `issued_at_us`, in UTC microseconds (monitor hold-out rows).
    pub issued_at_us: Option<i64>,
}

/// When a row's period starts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum At {
    /// `local` is [`PERIOD_FORMAT`], local civil time in the grain's zone, with no offset.
    PeriodStart { local: String },
    /// `k` steps after the period the row was issued in.
    Offset { k: u32 },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Dist {
    /// A normal distribution given by its mean and a central interval `[lo, hi]` holding
    /// `level` of the mass (`0 < level < 1`, `lo <= hi`), clipped to the target's support.
    NormalBand {
        mean: f64,
        lo: f64,
        hi: f64,
        level: f64,
    },
    /// Explicit quantiles: `levels` strictly ascending in `(0, 1)`, `q` the same length and
    /// finite ([`Dist::quantiles_ok`]).
    Quantiles { levels: Vec<f64>, q: Vec<f64> },
}

impl Dist {
    /// The rule for `Quantiles` levels: at least one, each inside `(0, 1)`, strictly ascending.
    pub fn levels_ok(levels: &[f64]) -> bool {
        !levels.is_empty()
            && levels.iter().all(|l| *l > 0.0 && *l < 1.0)
            && levels.windows(2).all(|w| w[0] < w[1])
    }

    /// Whether the router takes a `Quantiles { levels, q }`: [`Dist::levels_ok`] levels, and
    /// as many `q` as levels, every one finite. It does not ask `q` to be ordered.
    pub fn quantiles_ok(levels: &[f64], q: &[f64]) -> bool {
        Self::levels_ok(levels) && levels.len() == q.len() && q.iter().all(|v| v.is_finite())
    }

    /// Whether `q` never decreases: a producer's own check before it sends quantiles, on top
    /// of [`Dist::quantiles_ok`].
    pub fn q_ordered(q: &[f64]) -> bool {
        q.windows(2).all(|w| w[0] <= w[1])
    }
}

/// Lowercase hex of `bytes`, two characters a byte: how a digest or a `config_hash` is
/// written.
pub fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(s, "{b:02x}");
    }
    s
}

/// Splits `rows` into runs of at most [`MAX_COMMAND_ROWS`], keeping the order and every
/// other field. An empty command stays one (empty) command.
pub fn chunk(mut cmd: RecordCommand) -> Vec<RecordCommand> {
    if cmd.rows.len() <= MAX_COMMAND_ROWS {
        return vec![cmd];
    }
    let rows = std::mem::take(&mut cmd.rows);
    rows.chunks(MAX_COMMAND_ROWS)
        .map(|run| RecordCommand {
            rows: run.to_vec(),
            ..cmd.clone()
        })
        .collect()
}

/// A content digest of `cmd`: the 32 lowercase hex characters of a 128-bit hash of its JSON.
///
/// A producer's enqueuer passes it as a part of the queue's dedupe key,
/// `DedupeKey::for_spec(&spec, &[&workspace_id, &digest])`, so the same command queued while
/// one is live runs once. The queue's dedupe is live-only (a finished task frees the key); what
/// makes a repeat after that harmless is the writer's idempotency, not the key.
pub fn record_digest(cmd: &RecordCommand) -> String {
    let json = serde_json::to_vec(cmd)
        .expect("a record command is plain strings, numbers and maps, which always serialise");
    hex(&h128(&json))
}
