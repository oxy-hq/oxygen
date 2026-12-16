//! An ingest run's id: a hash of everything the call is, so two calls share an id only when
//! they would write the same rows.

use crate::rows::{DecisionRows, ProducerRows};
use oxy_airdynamic_wire::codes::{PredictionSource, WorldKind};
use oxy_airdynamic_wire::hash::{Encoder, h128};
use std::fmt::Write as _;
use std::sync::Arc;
use uuid::Uuid;

/// What an ingest run's id is computed from.
#[derive(Debug, Clone, Copy)]
pub struct IngestKey<'a> {
    pub workspace_id: Uuid,
    pub world: &'a str,
    pub world_kind: WorldKind,
    pub source: PredictionSource,
    /// The call's one clock reading.
    pub now_us: i64,
    /// The call's encoded input: [`prediction_payload`] or [`decision_payload`].
    pub payload: &'a [u8],
}

/// An ingest run's id: the hex of `h128` over the workspace, world, `world_kind`, source,
/// `now_us` and the call's whole input. Two calls get one id only when all of these are equal, so they write the
/// same rows and the store's ignore-a-second-append rule drops only an exact repeat. A call
/// that differs in any value, even at the same instant and keys, gets its own id and lands.
pub fn ingest_run_id(k: &IngestKey<'_>) -> Arc<str> {
    let mut e = Encoder::new();
    e.bytes(k.workspace_id.as_bytes());
    e.str(k.world);
    e.str(k.world_kind.as_str());
    e.str(k.source.as_str());
    e.i64(k.now_us);
    e.bytes(&(k.payload.len() as u64).to_le_bytes());
    e.bytes(k.payload);
    let hex = h128(&e.finish())
        .iter()
        .fold(String::with_capacity(32), |mut s, x| {
            let _ = write!(s, "{x:02x}");
            s
        });
    Arc::from(hex)
}

/// A float by its exact bits (`-0.0` and `0.0` differ: the rows would).
fn bits(e: &mut Encoder, v: f64) {
    e.bytes(&v.to_bits().to_le_bytes());
}

fn opt_f64(e: &mut Encoder, v: Option<f64>) {
    match v {
        Some(x) => {
            e.u8(1);
            bits(e, x);
        }
        None => e.u8(0),
    }
}

fn opt_i64(e: &mut Encoder, v: Option<i64>) {
    match v {
        Some(x) => {
            e.u8(1);
            e.i64(x);
        }
        None => e.u8(0),
    }
}

/// Every value of a producer's rows, column by column in row order, tagged `predictions`.
pub fn prediction_payload(r: &ProducerRows) -> Vec<u8> {
    let mut e = Encoder::new();
    e.str("predictions");
    e.str(&r.producer);
    e.i64(r.len() as i64);
    for i in 0..r.len() {
        e.str(&r.target[i].0);
        e.str(&r.entity[i]);
        e.i64(r.t[i]);
        e.i64(r.issued_at[i]);
        e.str(&r.model_version[i]);
        e.str(&r.config_hash[i]);
        opt_f64(&mut e, r.point[i]);
        opt_f64(&mut e, r.prob[i]);
        opt_f64(&mut e, r.epistemic_sd[i]);
    }
    e.i64(r.levels.len() as i64);
    r.levels.iter().for_each(|&v| bits(&mut e, v));
    e.i64(r.q.len() as i64);
    r.q.iter().for_each(|&v| bits(&mut e, v));
    for (f, col) in &r.features {
        e.str(&f.0);
        col.iter().for_each(|&v| bits(&mut e, v));
    }
    for (f, col) in &r.feature_available_at {
        e.str(&f.0);
        col.iter().for_each(|&v| opt_i64(&mut e, v));
    }
    e.finish()
}

/// Every value of a writer's decision rows, in row order, tagged `decisions`.
pub fn decision_payload(r: &DecisionRows) -> Vec<u8> {
    let mut e = Encoder::new();
    e.str("decisions");
    e.i64(r.len() as i64);
    for i in 0..r.len() {
        e.str(&r.series[i].0);
        e.i64(r.t[i]);
        e.str(&r.action[i].0);
        opt_f64(&mut e, r.recommended[i]);
        bits(&mut e, r.taken[i]);
        opt_f64(&mut e, r.propensity[i]);
        match &r.arm[i] {
            Some(a) => {
                e.u8(1);
                e.str(a);
            }
            None => e.u8(0),
        }
        e.str(&r.policy_version[i]);
    }
    e.finish()
}
