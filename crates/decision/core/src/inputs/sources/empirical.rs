use std::collections::BTreeMap;

use super::{DateDraws, Dates, InputError, Negatives, drawn, refuse};
use crate::Rng;
use crate::inputs::InputSource;

/// The drawn date's observed value, pooled across entities sharing a `group_by` value.
///
/// Pooled-history semantics: `values` is keyed by the pool value when `pool` names the
/// entity (else by the entity itself), so entities sharing a pool read the same history
/// and, with the shared date draw, get identical paths.
pub struct EmpiricalSource {
    pub group: String,
    pub values: BTreeMap<String, Vec<Option<f64>>>,
    pub pool: BTreeMap<String, String>,
    pub observable: Vec<bool>,
    pub block: usize,
    /// The run seed; the date draw is shared by the whole group.
    pub seed: u64,
    negative: Negatives,
    draws: DateDraws,
}

impl EmpiricalSource {
    pub fn new(
        group: String,
        values: BTreeMap<String, Vec<Option<f64>>>,
        pool: BTreeMap<String, String>,
        Dates {
            observable,
            block,
            seed,
        }: Dates,
    ) -> Self {
        Self {
            group,
            values,
            pool,
            observable,
            block,
            seed,
            negative: Negatives::default(),
            draws: DateDraws::default(),
        }
    }

    /// Draw in phase with a cycle of `period` steps (24 on an hourly history), so each
    /// future step reads history from the same phase (`date_blocks_phased`).
    pub fn with_period(mut self, period: usize) -> Self {
        self.draws = DateDraws::phased(period);
        self
    }

    /// Drawn values below zero (before any floor), counted once per (entity, scenario): the
    /// engine draws a path again when a later batch returns to its scenario, and such a
    /// repeat is not recounted.
    /// A resumed run counts only the scenarios it materialized in that attempt.
    pub fn negative_draws(&self) -> u64 {
        self.negative.total()
    }
}

impl InputSource for EmpiricalSource {
    fn path(
        &self,
        input: &str,
        entity: &str,
        scenario: u32,
        _rng: &mut Rng,
        steps: usize,
    ) -> Result<Vec<f64>, InputError> {
        let key = self.pool.get(entity).map_or(entity, String::as_str);
        let history = self.values.get(key).ok_or_else(|| {
            // Not the key: it is the entity or its pool, and the reason is stored for every
            // caller who may see the run (DE-25). The refusal carries the entity, which the
            // run logs.
            refuse(
                input,
                entity,
                "no history for this entity or its pool".into(),
            )
        })?;
        let idx = (self.draws).get(
            (self.seed, &self.group),
            scenario,
            &self.observable,
            steps,
            self.block,
        )?;
        let mut out = Vec::with_capacity(steps);
        let mut negative = 0u64;
        for &i in idx.iter() {
            let v = drawn(history, i, self.block, input, entity)?;
            if v < 0.0 {
                negative += 1;
            }
            out.push(v);
        }
        self.negative.record(entity, scenario, negative);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inputs::sources::{rng, some};

    #[test]
    fn empirical_draws_only_observed_values() {
        let mut vals = some(&(0..20).map(|i| i as f64).collect::<Vec<_>>());
        vals[0] = None;
        vals[7] = None;
        let obs: Vec<bool> = vals.iter().map(|v| v.is_some()).collect();
        let s = EmpiricalSource::new(
            "g".into(),
            BTreeMap::from([("A".to_string(), vals)]),
            BTreeMap::new(),
            Dates {
                observable: obs,
                block: 3,
                seed: 11,
            },
        );
        for sc in 0..20 {
            for v in s.path("d", "A", sc, &mut rng(), 30).unwrap() {
                assert!(v != 0.0 && v != 7.0, "drew masked value {v}");
            }
        }
    }

    #[test]
    fn group_by_pools_entities() {
        let s = EmpiricalSource::new(
            "g".into(),
            BTreeMap::from([
                (
                    "east".to_string(),
                    some(&(0..20).map(|i| i as f64).collect::<Vec<_>>()),
                ),
                ("lone".to_string(), some(&[-1.0; 20])),
            ]),
            BTreeMap::from([
                ("A".to_string(), "east".to_string()),
                ("B".to_string(), "east".to_string()),
            ]),
            Dates {
                observable: vec![true; 20],
                block: 3,
                seed: 11,
            },
        );
        let a = s.path("d", "A", 2, &mut rng(), 8).unwrap();
        let b = s.path("d", "B", 2, &mut rng(), 8).unwrap();
        assert_eq!(a, b);
        assert!(a.iter().all(|v| *v >= 0.0));
        // an entity outside the pool map reads its own history
        let c = s.path("d", "lone", 2, &mut rng(), 8).unwrap();
        assert_eq!(c, vec![-1.0; 8]);
    }

    /// DE-25: the reason is stored for every caller who may see the run, so it names
    /// neither the entity nor the `group_by` pool it reads (a value of another entity's).
    #[test]
    fn a_missing_pool_is_refused_without_naming_it() {
        let s = EmpiricalSource::new(
            "g".into(),
            BTreeMap::new(),
            BTreeMap::from([("STORE-42".to_string(), "region-north".to_string())]),
            Dates {
                observable: vec![true; 20],
                block: 3,
                seed: 11,
            },
        );
        let e = s.path("d", "STORE-42", 0, &mut rng(), 8).unwrap_err();
        assert!(e.why.contains("no history"), "{}", e.why);
        assert!(!e.why.contains("region-north"), "{}", e.why);
        assert!(!e.why.contains("STORE-42"), "{}", e.why);
    }

    #[test]
    fn the_date_draw_is_computed_once_per_scenario() {
        let s = EmpiricalSource::new(
            "g".into(),
            BTreeMap::from([
                ("east".to_string(), some(&[1.0; 20])),
                ("C".to_string(), some(&[2.0; 20])),
            ]),
            BTreeMap::from([
                ("A".to_string(), "east".to_string()),
                ("B".to_string(), "east".to_string()),
            ]),
            Dates {
                observable: vec![true; 20],
                block: 3,
                seed: 11,
            },
        );
        for e in ["A", "B", "C"] {
            for sc in 0..5 {
                s.path("d", e, sc, &mut rng(), 6).unwrap();
            }
        }
        assert_eq!(s.draws.computed(), 5);
    }
}
