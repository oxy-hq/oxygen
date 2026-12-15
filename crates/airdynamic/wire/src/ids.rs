//! Content-addressed ids for predictions and observation versions.

use crate::codes::{CensorKind, WorldKind};
use crate::hash::{Encoder, h128};

/// The fields a prediction id is hashed from.
#[derive(Debug, Clone, Copy)]
pub struct PredictionKey<'a> {
    pub world: &'a str,
    pub world_kind: WorldKind,
    pub target: &'a str,
    pub series_key: &'a str,
    pub producer: &'a str,
    pub model_version: &'a str,
    pub config_hash: &'a str,
    pub issued_at_us: i64,
    pub target_step: i64,
}

/// `h128` of the key's fields in declaration order; `world_kind` as its `as_str` name.
pub fn prediction_id(k: &PredictionKey) -> [u8; 16] {
    let mut e = Encoder::new();
    for s in [
        k.world,
        k.world_kind.as_str(),
        k.target,
        k.series_key,
        k.producer,
        k.model_version,
        k.config_hash,
    ] {
        e.str(s);
    }
    e.i64(k.issued_at_us);
    e.i64(k.target_step);
    h128(&e.finish())
}

/// `h128` of `f64(lo) ‖ f64(hi) ‖ u8(kind)`.
pub fn obs_version(lo: f64, hi: f64, kind: CensorKind) -> [u8; 16] {
    let mut e = Encoder::new();
    e.f64(lo);
    e.f64(hi);
    e.u8(kind as u8);
    h128(&e.finish())
}
