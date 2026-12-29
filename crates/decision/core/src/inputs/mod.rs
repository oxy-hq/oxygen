//! Exogenous input sources and scenario path materialization.

use std::collections::BTreeMap;

pub mod bootstrap;
pub mod sources;

use crate::Rng;
use crate::seed::input_stream;

/// A source could not produce a path.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("input `{input}` for entity `{entity}`: {why}")]
pub struct InputError {
    pub input: String,
    pub entity: String,
    pub why: String,
}

pub trait InputSource {
    /// One path of `steps` values. `rng` is `input_stream(seed, input, entity, scenario)`.
    /// The answer must depend on these arguments and `rng` only: a run may ask once and read
    /// the path in many batches, or ask again and expect the same one.
    fn path(
        &self,
        input: &str,
        entity: &str,
        scenario: u32,
        rng: &mut Rng,
        steps: usize,
    ) -> Result<Vec<f64>, InputError>;
}

fn lookup(
    map: Option<&Vec<f64>>,
    input: &str,
    entity: &str,
    steps: usize,
) -> Result<Vec<f64>, InputError> {
    let err = |why: String| InputError {
        input: input.to_string(),
        entity: entity.to_string(),
        why,
    };
    let path = map.ok_or_else(|| err("no path supplied".to_string()))?;
    if path.len() != steps {
        return Err(err(format!(
            "path has {} values, expected {steps}",
            path.len()
        )));
    }
    Ok(path.clone())
}

/// The same path in every scenario, keyed `(input, entity)`.
pub struct FixedPaths(pub BTreeMap<(String, String), Vec<f64>>);

impl InputSource for FixedPaths {
    fn path(
        &self,
        input: &str,
        entity: &str,
        _scenario: u32,
        _rng: &mut Rng,
        steps: usize,
    ) -> Result<Vec<f64>, InputError> {
        lookup(
            self.0.get(&(input.to_string(), entity.to_string())),
            input,
            entity,
            steps,
        )
    }
}

/// One path per scenario, keyed `(input, entity, scenario)`.
pub struct ScenarioPaths(pub BTreeMap<(String, String, u32), Vec<f64>>);

impl InputSource for ScenarioPaths {
    fn path(
        &self,
        input: &str,
        entity: &str,
        scenario: u32,
        _rng: &mut Rng,
        steps: usize,
    ) -> Result<Vec<f64>, InputError> {
        lookup(
            self.0
                .get(&(input.to_string(), entity.to_string(), scenario)),
            input,
            entity,
            steps,
        )
    }
}

/// Base (unadjusted) paths for the scenario indices in `scenarios`, laid out
/// `[input][row][t]` for one candidate, with row = scenario position in the
/// slice × entities + entity position (candidates share them).
pub fn materialize(
    sources: &BTreeMap<String, Box<dyn InputSource + '_>>,
    entities: &[String],
    scenarios: &[u32],
    steps: usize,
    seed: u64,
) -> Result<BTreeMap<String, Vec<Vec<f64>>>, InputError> {
    let mut out = BTreeMap::new();
    for (input, source) in sources {
        let mut rows = Vec::with_capacity(scenarios.len() * entities.len());
        for &scenario in scenarios {
            for entity in entities {
                let mut rng = input_stream(seed, input, entity, scenario);
                rows.push(source.path(input, entity, scenario, &mut rng, steps)?);
            }
        }
        out.insert(input.clone(), rows);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(i: &str, e: &str) -> (String, String) {
        (i.to_string(), e.to_string())
    }

    fn boxed(s: impl InputSource + 'static) -> BTreeMap<String, Box<dyn InputSource>> {
        BTreeMap::from([("demand".to_string(), Box::new(s) as Box<dyn InputSource>)])
    }

    #[test]
    fn fixed_paths_are_the_same_in_every_scenario() {
        let fixed = FixedPaths(BTreeMap::from([
            (key("demand", "A"), vec![1.0, 2.0, 3.0]),
            (key("demand", "B"), vec![4.0, 5.0, 6.0]),
        ]));
        let ents = vec!["A".to_string(), "B".to_string()];
        let out = materialize(&boxed(fixed), &ents, &[0, 1], 3, 7).unwrap();
        let rows = &out["demand"];
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0], rows[2]);
        assert_eq!(rows[1], rows[3]);
        assert_eq!(rows[1], vec![4.0, 5.0, 6.0]);
    }

    #[test]
    fn scenario_paths_follow_the_scenario_index() {
        let mut m = BTreeMap::new();
        m.insert(("demand".to_string(), "A".to_string(), 5), vec![9.0]);
        m.insert(("demand".to_string(), "A".to_string(), 2), vec![1.0]);
        let ents = vec!["A".to_string()];
        let out = materialize(&boxed(ScenarioPaths(m)), &ents, &[5, 2], 1, 7).unwrap();
        assert_eq!(out["demand"], vec![vec![9.0], vec![1.0]]);
    }

    #[test]
    fn a_missing_path_names_input_and_entity() {
        let fixed = FixedPaths(BTreeMap::from([(key("demand", "A"), vec![1.0])]));
        let ents = vec!["A".to_string(), "B".to_string()];
        let err = materialize(&boxed(fixed), &ents, &[0], 1, 7).unwrap_err();
        assert_eq!(err.input, "demand");
        assert_eq!(err.entity, "B");
    }

    #[test]
    fn a_path_of_the_wrong_length_is_refused() {
        let fixed = FixedPaths(BTreeMap::from([(key("demand", "A"), vec![1.0, 2.0])]));
        let ents = vec!["A".to_string()];
        let err = materialize(&boxed(fixed), &ents, &[0], 3, 7).unwrap_err();
        assert!(err.why.contains('2') && err.why.contains('3'));
    }
}
