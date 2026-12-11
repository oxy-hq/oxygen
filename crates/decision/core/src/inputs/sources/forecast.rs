use std::collections::BTreeMap;

use super::{DateDraws, InputError, Negatives, drawn, refuse};
use crate::Rng;
use crate::inputs::InputSource;

/// How a forecast's error is drawn around the customer's point series.
pub enum ErrorModel {
    /// `actual - past forecast` per date; the draw is the shared date block draw.
    Residuals {
        pool: BTreeMap<String, Vec<Option<f64>>>,
        observable: Vec<bool>,
        block: usize,
        group: String,
    },
    /// Seeded normal noise of `relative` (sigma / level) times the point value.
    DeclaredSpread { relative: f64 },
}

/// The customer's future series plus an error: learned from past forecasts, or declared.
pub struct ForecastSource {
    pub point: BTreeMap<String, Vec<f64>>,
    pub errors: ErrorModel,
    /// The run seed; the residual date draw is shared by the whole group.
    pub seed: u64,
    negative: Negatives,
    draws: DateDraws,
}

impl ForecastSource {
    pub fn new(point: BTreeMap<String, Vec<f64>>, errors: ErrorModel, seed: u64) -> Self {
        Self {
            point,
            errors,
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

    /// Drawn values below zero, counted once per (entity, scenario) like the other sources.
    pub fn negative_draws(&self) -> u64 {
        self.negative.total()
    }

    fn residual_path(
        &self,
        (input, entity): (&str, &str),
        scenario: u32,
        point: &[f64],
        steps: usize,
    ) -> Result<Vec<f64>, InputError> {
        let ErrorModel::Residuals {
            pool,
            observable,
            block,
            group,
        } = &self.errors
        else {
            unreachable!("residual_path is only called for Residuals");
        };
        let pool = pool
            .get(entity)
            .ok_or_else(|| refuse(input, entity, "no forecast error history for entity".into()))?;
        let idx = (self.draws).get((self.seed, group), scenario, observable, steps, *block)?;
        idx.iter()
            .enumerate()
            .map(|(t, &i)| Ok(point[t] + drawn(pool, i, *block, input, entity)?))
            .collect()
    }
}

impl InputSource for ForecastSource {
    fn path(
        &self,
        input: &str,
        entity: &str,
        scenario: u32,
        rng: &mut Rng,
        steps: usize,
    ) -> Result<Vec<f64>, InputError> {
        let point = self
            .point
            .get(entity)
            .ok_or_else(|| refuse(input, entity, "no forecast for entity".into()))?;
        if point.len() < steps {
            return Err(refuse(
                input,
                entity,
                format!("forecast has {} values, expected {steps}", point.len()),
            ));
        }
        let out: Vec<f64> = match &self.errors {
            ErrorModel::Residuals { .. } => {
                self.residual_path((input, entity), scenario, point, steps)?
            }
            ErrorModel::DeclaredSpread { relative } => point[..steps]
                .iter()
                .map(|&p| p + p * relative * rng.normal())
                .collect(),
        };
        let negative = out.iter().filter(|v| **v < 0.0).count() as u64;
        self.negative.record(entity, scenario, negative);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inputs::bootstrap::{Draw, date_blocks};
    use crate::inputs::sources::{rng, some};
    use crate::seed::input_stream;

    fn forecast_res(point: Vec<f64>, pool: Vec<Option<f64>>) -> ForecastSource {
        let n = pool.len();
        ForecastSource::new(
            BTreeMap::from([("A".to_string(), point)]),
            ErrorModel::Residuals {
                pool: BTreeMap::from([("A".to_string(), pool)]),
                observable: vec![true; n],
                block: 3,
                group: "g".into(),
            },
            11,
        )
    }

    #[test]
    fn forecast_with_error_history_bootstraps_errors() {
        let pool: Vec<f64> = (0..20).map(|i| i as f64 * 0.5).collect();
        let point = vec![10.0, 11.0, 12.0, 13.0, 14.0, 15.0];
        let s = forecast_res(point.clone(), some(&pool));
        let idx = date_blocks(
            Draw {
                seed: 11,
                group: "g",
                scenario: 4,
            },
            &[true; 20],
            6,
            3,
        )
        .unwrap();
        let got = s.path("receipts", "A", 4, &mut rng(), 6).unwrap();
        let want: Vec<f64> = idx
            .iter()
            .enumerate()
            .map(|(t, &i)| point[t] + pool[i])
            .collect();
        assert_eq!(got, want);
        // a masked draw reads the nearest error of its phase (3 steps on), never a 0
        let mut holes = some(&pool);
        holes[3] = None;
        let masked = forecast_res(point.clone(), holes);
        for sc in 0..40 {
            let idx = date_blocks(
                Draw {
                    seed: 11,
                    group: "g",
                    scenario: sc,
                },
                &[true; 20],
                6,
                3,
            )
            .unwrap();
            let got = masked.path("r", "A", sc, &mut rng(), 6).unwrap();
            for (t, &i) in idx.iter().enumerate() {
                let error = if i == 3 { pool[0] } else { pool[i] };
                assert_eq!(got[t], point[t] + error, "scenario {sc}, step {t}");
            }
        }
    }

    #[test]
    fn declared_spread_is_seeded_normal() {
        let point = vec![100.0; 5];
        let s = ForecastSource::new(
            BTreeMap::from([("A".to_string(), point)]),
            ErrorModel::DeclaredSpread { relative: 0.2 },
            11,
        );
        let a = s
            .path("r", "A", 3, &mut input_stream(11, "r", "A", 3), 5)
            .unwrap();
        let b = s
            .path("r", "A", 3, &mut input_stream(11, "r", "A", 3), 5)
            .unwrap();
        assert_eq!(a, b);
        let mut z = input_stream(11, "r", "A", 3);
        let want: Vec<f64> = (0..5).map(|_| 100.0 + 100.0 * 0.2 * z.normal()).collect();
        assert_eq!(a, want);
        let c = s
            .path("r", "A", 4, &mut input_stream(11, "r", "A", 4), 5)
            .unwrap();
        assert_ne!(a, c);
        // the spread is about relative * level
        let draws: Vec<f64> = (0..2000)
            .map(|sc| {
                s.path("r", "A", sc, &mut input_stream(11, "r", "A", sc), 1)
                    .unwrap()[0]
            })
            .collect();
        let mean = draws.iter().sum::<f64>() / 2000.0;
        let sd = (draws.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / 2000.0).sqrt();
        assert!(
            (mean - 100.0).abs() < 2.0 && (sd - 20.0).abs() < 2.0,
            "{mean} {sd}"
        );
    }

    #[test]
    fn forecast_shorter_than_horizon_is_refused() {
        let s = forecast_res(vec![1.0; 2], some(&[0.0; 20]));
        let err = s.path("receipts", "A", 0, &mut rng(), 5).unwrap_err();
        assert_eq!((err.input.as_str(), err.entity.as_str()), ("receipts", "A"));
        let d = ForecastSource::new(
            BTreeMap::from([("A".to_string(), vec![1.0; 2])]),
            ErrorModel::DeclaredSpread { relative: 0.1 },
            11,
        );
        let err = d.path("receipts", "A", 0, &mut rng(), 5).unwrap_err();
        assert_eq!((err.input.as_str(), err.entity.as_str()), ("receipts", "A"));
    }

    #[test]
    fn forecast_negative_draws_are_counted_once() {
        let s = forecast_res(vec![1.0; 5], some(&[-10.0; 20]));
        s.path("r", "A", 0, &mut rng(), 5).unwrap();
        s.path("r", "A", 0, &mut rng(), 5).unwrap();
        assert_eq!(s.negative_draws(), 5);
    }

    #[test]
    fn the_date_draw_is_computed_once_per_scenario() {
        let both = |v: Vec<Option<f64>>| {
            BTreeMap::from([("A".to_string(), v.clone()), ("B".to_string(), v)])
        };
        let s = ForecastSource::new(
            BTreeMap::from([
                ("A".to_string(), vec![1.0; 6]),
                ("B".to_string(), vec![2.0; 6]),
            ]),
            ErrorModel::Residuals {
                pool: both(some(&[0.5; 20])),
                observable: vec![true; 20],
                block: 3,
                group: "g".into(),
            },
            11,
        );
        for e in ["A", "B"] {
            for sc in 0..3 {
                s.path("r", e, sc, &mut rng(), 6).unwrap();
            }
        }
        assert_eq!(s.draws.computed(), 3);
    }
}
