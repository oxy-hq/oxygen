//! Seeded stream labels. Labels use entity keys, never indices, so adding an
//! entity or input never reshuffles another's stream.

use oxy_simulation::Rng;

/// The stream for one exogenous input of one entity in one scenario.
pub fn input_stream(seed: u64, input: &str, entity: &str, scenario: u32) -> Rng {
    Rng::stream(seed, &format!("input/{input}/{entity}/{scenario}"))
}

/// The stream a join group's date-block bootstrap draws from in one scenario. The label
/// carries the group and scenario only, never an input or entity, so every input and entity
/// in the group shares one draw and adding either changes no date.
pub fn date_stream(seed: u64, group: &str, scenario: u32) -> Rng {
    Rng::stream(seed, &format!("dates/{group}/{scenario}"))
}

/// The stream for one causal edge in one scenario.
pub fn causal_stream(seed: u64, edge: &str, scenario: u32) -> Rng {
    Rng::stream(seed, &format!("causal/{edge}/{scenario}"))
}

/// The stream a decision module's `batch.random(row)` draws from for one row in one call:
/// export `export` at step `t`, for the row's entity and scenario. Keyed like the inputs, by
/// entity key and scenario id and never by row index, so a row draws the same numbers for
/// every candidate and however the run splits its batches (review M3).
///
/// The engine never draws from it. The decision isolate (`api-custom-apps`'
/// `decision/seed.rs`) seeds the row's `mulberry32` from the high 32 bits of this stream's
/// first draw, and a test there checks it against this function.
pub fn module_stream(seed: u64, export: &str, t: usize, entity: &str, scenario: u32) -> Rng {
    Rng::stream(seed, &format!("module/{export}/{t}/{entity}/{scenario}"))
}

/// The stream the parameter search draws from.
pub fn search_stream(seed: u64) -> Rng {
    Rng::stream(seed, "search")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_entitys_stream_ignores_other_entities() {
        let a: Vec<f64> = {
            let mut r = input_stream(42, "demand", "A", 3);
            (0..8).map(|_| r.uniform()).collect()
        };
        let mut other = input_stream(42, "demand", "B", 3);
        for _ in 0..100 {
            other.uniform();
        }
        let again: Vec<f64> = {
            let mut r = input_stream(42, "demand", "A", 3);
            (0..8).map(|_| r.uniform()).collect()
        };
        assert_eq!(a, again);
    }

    #[test]
    fn scenarios_inputs_and_edges_get_distinct_streams() {
        let first = |mut r: Rng| r.uniform();
        let xs = [
            first(input_stream(42, "demand", "A", 0)),
            first(input_stream(42, "demand", "A", 1)),
            first(input_stream(42, "lead", "A", 0)),
            first(causal_stream(42, "demand", 0)),
            first(module_stream(42, "demand", 0, "A", 0)),
            first(module_stream(42, "demand", 1, "A", 0)),
            first(module_stream(42, "demand", 0, "B", 0)),
            first(module_stream(42, "demand", 0, "A", 1)),
            first(module_stream(42, "other", 0, "A", 0)),
        ];
        for i in 0..xs.len() {
            for j in i + 1..xs.len() {
                assert_ne!(xs[i], xs[j]);
            }
        }
    }
}
