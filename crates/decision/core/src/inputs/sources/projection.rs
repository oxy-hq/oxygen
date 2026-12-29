use std::collections::BTreeMap;

use super::{DateDraws, Dates, InputError, Negatives, drawn, refuse};
use crate::Rng;
use crate::inputs::InputSource;

/// `point[t] + residual[drawn date]`, optionally floored.
pub struct ProjectionSource {
    pub group: String,
    pub point: BTreeMap<String, Vec<f64>>,
    pub residuals: BTreeMap<String, Vec<Option<f64>>>,
    pub observable: Vec<bool>,
    pub block: usize,
    pub floor: Option<f64>,
    /// The run seed; the date draw is shared by the whole group.
    pub seed: u64,
    negative: Negatives,
    draws: DateDraws,
}

impl ProjectionSource {
    pub fn new(
        group: String,
        point: BTreeMap<String, Vec<f64>>,
        residuals: BTreeMap<String, Vec<Option<f64>>>,
        Dates {
            observable,
            block,
            seed,
        }: Dates,
        floor: Option<f64>,
    ) -> Self {
        Self {
            group,
            point,
            residuals,
            observable,
            block,
            floor,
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

impl InputSource for ProjectionSource {
    fn path(
        &self,
        input: &str,
        entity: &str,
        scenario: u32,
        _rng: &mut Rng,
        steps: usize,
    ) -> Result<Vec<f64>, InputError> {
        let point = self
            .point
            .get(entity)
            .ok_or_else(|| refuse(input, entity, "no point forecast for entity".into()))?;
        if point.len() < steps {
            return Err(refuse(
                input,
                entity,
                format!(
                    "point forecast has {} values, expected {steps}",
                    point.len()
                ),
            ));
        }
        let residuals = self
            .residuals
            .get(entity)
            .ok_or_else(|| refuse(input, entity, "no residual history for entity".into()))?;
        let idx = (self.draws).get(
            (self.seed, &self.group),
            scenario,
            &self.observable,
            steps,
            self.block,
        )?;
        let mut out = Vec::with_capacity(steps);
        let mut negative = 0u64;
        for (t, &i) in idx.iter().enumerate() {
            let v = point[t] + drawn(residuals, i, self.block, input, entity)?;
            if v < 0.0 {
                negative += 1;
            }
            out.push(self.floor.map_or(v, |f| v.max(f)));
        }
        self.negative.record(entity, scenario, negative);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inputs::bootstrap::{Draw, date_blocks};
    use crate::inputs::sources::EmpiricalSource;
    use crate::inputs::sources::{rng, some};

    fn proj(
        point: &[(&str, Vec<f64>)],
        res: &[(&str, Vec<Option<f64>>)],
        obs: Vec<bool>,
        floor: Option<f64>,
    ) -> ProjectionSource {
        ProjectionSource::new(
            "g".into(),
            point
                .iter()
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect(),
            res.iter()
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect(),
            Dates {
                observable: obs,
                block: 3,
                seed: 11,
            },
            floor,
        )
    }

    #[test]
    fn projection_path_is_point_plus_drawn_residual() {
        let res: Vec<f64> = (0..20).map(|i| i as f64 * 0.5).collect();
        let s = proj(
            &[("A", vec![100.0; 6])],
            &[("A", some(&res))],
            vec![true; 20],
            None,
        );
        let idx = date_blocks(
            Draw {
                seed: 11,
                group: "g",
                scenario: 4,
            },
            &s.observable,
            6,
            3,
        )
        .unwrap();
        let got = s.path("demand", "A", 4, &mut rng(), 6).unwrap();
        let want: Vec<f64> = idx.iter().map(|&i| 100.0 + res[i]).collect();
        assert_eq!(got, want);
    }

    #[test]
    fn floor_clamps() {
        let s = proj(
            &[("A", vec![1.0; 5])],
            &[("A", some(&[-10.0; 20]))],
            vec![true; 20],
            Some(0.0),
        );
        assert_eq!(s.path("d", "A", 0, &mut rng(), 5).unwrap(), vec![0.0; 5]);
    }

    #[test]
    fn missing_entity_is_refused() {
        let s = proj(
            &[("A", vec![1.0; 5])],
            &[("A", some(&[0.0; 20]))],
            vec![true; 20],
            None,
        );
        let err = s.path("demand", "Z", 0, &mut rng(), 5).unwrap_err();
        assert_eq!((err.input.as_str(), err.entity.as_str()), ("demand", "Z"));
        let e = EmpiricalSource::new(
            "g".into(),
            BTreeMap::new(),
            BTreeMap::new(),
            Dates {
                observable: vec![true; 20],
                block: 3,
                seed: 11,
            },
        );
        let err = e.path("demand", "Z", 0, &mut rng(), 5).unwrap_err();
        assert_eq!((err.input.as_str(), err.entity.as_str()), ("demand", "Z"));
        // point shorter than steps is refused too
        let short = proj(
            &[("A", vec![1.0; 2])],
            &[("A", some(&[0.0; 20]))],
            vec![true; 20],
            None,
        );
        assert!(short.path("demand", "A", 0, &mut rng(), 5).is_err());
    }

    #[test]
    fn negative_draws_are_counted() {
        let s = proj(
            &[("A", vec![1.0; 5])],
            &[("A", some(&[-10.0; 20]))],
            vec![true; 20],
            Some(0.0),
        );
        assert_eq!(s.negative_draws(), 0);
        s.path("d", "A", 0, &mut rng(), 5).unwrap();
        assert_eq!(s.negative_draws(), 5);
        s.path("d", "A", 1, &mut rng(), 5).unwrap();
        assert_eq!(s.negative_draws(), 10);
    }

    #[test]
    fn negative_draws_do_not_depend_on_batching() {
        let s = proj(
            &[("A", vec![1.0; 5])],
            &[("A", some(&[-10.0; 20]))],
            vec![true; 20],
            None,
        );
        s.path("d", "A", 0, &mut rng(), 5).unwrap();
        let once = s.negative_draws();
        s.path("d", "A", 0, &mut rng(), 5).unwrap();
        s.path("d", "A", 0, &mut rng(), 5).unwrap();
        assert_eq!(s.negative_draws(), once);
        let e = EmpiricalSource::new(
            "g".into(),
            BTreeMap::from([("A".to_string(), some(&[-1.0; 20]))]),
            BTreeMap::new(),
            Dates {
                observable: vec![true; 20],
                block: 3,
                seed: 11,
            },
        );
        e.path("d", "A", 0, &mut rng(), 5).unwrap();
        let once = e.negative_draws();
        e.path("d", "A", 0, &mut rng(), 5).unwrap();
        assert_eq!((once, e.negative_draws()), (5, 5));
    }

    /// Review minor 5: one date draw per scenario, however many entities read it and in
    /// whichever order (the view goes entity by entity, `materialize` scenario by scenario).
    #[test]
    fn the_date_draw_is_computed_once_per_scenario() {
        let res = some(&(0..20).map(|i| i as f64).collect::<Vec<_>>());
        let s = proj(
            &[
                ("A", vec![1.0; 6]),
                ("B", vec![2.0; 6]),
                ("C", vec![3.0; 6]),
            ],
            &[("A", res.clone()), ("B", res.clone()), ("C", res)],
            vec![true; 20],
            None,
        );
        let mut by_entity = vec![];
        for e in ["A", "B", "C"] {
            for sc in 0..4 {
                by_entity.push(s.path("d", e, sc, &mut rng(), 6).unwrap());
            }
        }
        for sc in 0..4 {
            for (k, e) in ["A", "B", "C"].into_iter().enumerate() {
                let again = s.path("d", e, sc, &mut rng(), 6).unwrap();
                assert_eq!(again, by_entity[k * 4 + sc as usize], "{e} {sc}");
            }
        }
        assert_eq!(s.draws.computed(), 4);
    }
}
