//! Pure input sources that resample per-entity history on shared date blocks.
//!
//! History is indexed by step: oxy-decision has no date type, and step 0 is the oldest
//! fetched bucket. Every source draws its indices with `date_blocks(seed, group, ..)`, so
//! every input and entity in a join group shares one draw; a source computes each
//! (scenario, steps) draw once ([`DateDraws`]). Projection and empirical never use
//! the `rng` argument (all randomness is the date draw); a declared forecast spread does.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use super::InputError;
use super::bootstrap::{Draw, date_blocks_phased};

mod empirical;
mod forecast;
mod projection;

pub use empirical::EmpiricalSource;

/// How a source draws its history dates: which buckets are observable, the block length,
/// and the run seed the group's draw is keyed on.
#[derive(Clone, Debug)]
pub struct Dates {
    pub observable: Vec<bool>,
    pub block: usize,
    pub seed: u64,
}
pub use forecast::{ErrorModel, ForecastSource};
pub use projection::ProjectionSource;

pub(super) fn refuse(input: &str, entity: &str, why: String) -> InputError {
    InputError {
        input: input.to_string(),
        entity: entity.to_string(),
        why,
    }
}

/// Negative draws, counted once per (entity, scenario): the first computation of a path
/// counts, a repeat (the engine draws a path again when a later batch returns to its
/// scenario) does not (B7). Held as one key per entity, one bit per (entity, scenario)
/// counted and a running total (review I6): never a key per (entity, scenario), which the
/// view's up-front sampling of every scenario would grow to entities × scenarios cloned keys.
#[derive(Default)]
pub(super) struct Negatives(Mutex<Counted>);

#[derive(Default)]
struct Counted {
    entity: HashMap<String, usize>,
    /// Per entity index, a bitset of the scenarios counted.
    scenarios: Vec<Vec<u64>>,
    total: u64,
}

impl Negatives {
    pub(super) fn record(&self, entity: &str, scenario: u32, count: u64) {
        let mut guard = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let Counted {
            entity: index,
            scenarios,
            total,
        } = &mut *guard;
        let e = match index.get(entity) {
            Some(&e) => e,
            None => {
                index.insert(entity.to_string(), scenarios.len());
                scenarios.push(Vec::new());
                scenarios.len() - 1
            }
        };
        let (word, bit) = ((scenario / 64) as usize, 1u64 << (scenario % 64));
        let bits = &mut scenarios[e];
        if bits.len() <= word {
            bits.resize(word + 1, 0);
        }
        if bits[word] & bit == 0 {
            bits[word] |= bit;
            *total = total.saturating_add(count);
        }
    }

    pub(super) fn total(&self) -> u64 {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).total
    }

    /// The entity keys held (one clone each).
    #[cfg(test)]
    fn keys_held(&self) -> usize {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entity
            .len()
    }
}

/// A source's date draws, `date_blocks` for its group per (scenario, steps), computed once
/// and shared by every entity of the source (review minor 5): the draw depends on neither
/// input nor entity. It holds `steps` indices per scenario drawn, as one entity's paths do.
#[derive(Default)]
pub(super) struct DateDraws {
    drawn: Mutex<HashMap<(u32, usize), Arc<Vec<usize>>>>,
    computed: AtomicUsize,
    /// The cycle the draw keeps in phase with (`date_blocks_phased`); 0 or 1 is none.
    period: usize,
}

impl DateDraws {
    /// Draws kept in phase with a cycle of `period` steps (24 for an hourly history).
    pub(super) fn phased(period: usize) -> Self {
        Self {
            period,
            ..Self::default()
        }
    }

    pub(super) fn get(
        &self,
        (seed, group): (u64, &str),
        scenario: u32,
        observable: &[bool],
        steps: usize,
        block: usize,
    ) -> Result<Arc<Vec<usize>>, InputError> {
        let key = (scenario, steps);
        if let Some(hit) = self.lock().get(&key) {
            return Ok(hit.clone());
        }
        let idx = date_blocks_phased(
            Draw {
                seed,
                group,
                scenario,
            },
            observable,
            steps,
            block,
            self.period,
        )?;
        self.computed.fetch_add(1, Ordering::Relaxed);
        Ok(self
            .lock()
            .entry(key)
            .or_insert_with(|| Arc::new(idx))
            .clone())
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<(u32, usize), Arc<Vec<usize>>>> {
        self.drawn.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// How many draws were computed (each is one `date_blocks` call).
    #[cfg(test)]
    pub(super) fn computed(&self) -> usize {
        self.computed.load(Ordering::Relaxed)
    }
}

/// A history value at a drawn index. The draw is shared by the join group, so under
/// `censored: per_entity_nearest` it can land on a day `fit_only_when` left out for this
/// entity only (its own stockout; under the default `group` rule it never does): that day
/// reads the entity's nearest observed day `period` steps apart (the same weekday), the
/// earlier on a tie, so the days before a stockout stand in for it; with no observed day
/// of that phase, its nearest observed day. Never a silent 0.
pub(super) fn drawn(
    series: &[Option<f64>],
    idx: usize,
    period: usize,
    input: &str,
    entity: &str,
) -> Result<f64, InputError> {
    match series.get(idx) {
        Some(Some(v)) => Ok(*v),
        Some(None) => (nearest(series, idx, period.max(1)).or_else(|| nearest(series, idx, 1)))
            .ok_or_else(|| refuse(input, entity, "history has no observed value".into())),
        None => Err(refuse(
            input,
            entity,
            format!(
                "drawn index {idx} is past the history of {} values",
                series.len()
            ),
        )),
    }
}

/// The observed value nearest `idx` among the steps a whole number of `step`s from it,
/// the earlier first at each distance.
fn nearest(series: &[Option<f64>], idx: usize, step: usize) -> Option<f64> {
    let at = |i: usize| series.get(i).copied().flatten();
    (1..=series.len() / step).find_map(|n| {
        let d = n * step;
        idx.checked_sub(d).and_then(at).or_else(|| at(idx + d))
    })
}

#[cfg(test)]
fn rng() -> crate::Rng {
    crate::seed::input_stream(1, "i", "e", 0)
}

#[cfg(test)]
fn some(v: &[f64]) -> Vec<Option<f64>> {
    v.iter().map(|x| Some(*x)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Review I6: the count holds one key per entity, never one per (entity, scenario),
    /// and the first count of a path stands (B7's dedupe).
    #[test]
    fn negatives_hold_no_key_per_scenario() {
        let n = Negatives::default();
        for scenario in [0, 1, 63, 64, 199, 4_000_000] {
            for entity in ["A", "B", "C"] {
                n.record(entity, scenario, 2);
                n.record(entity, scenario, 9);
            }
        }
        assert_eq!(n.total(), 6 * 3 * 2, "a repeat of a path is not recounted");
        assert_eq!(n.keys_held(), 3, "one key per entity");
    }

    /// A draw on a day the entity was censored reads its nearest observed day one period
    /// apart (the same weekday), the earlier on a tie: the days before a stockout.
    #[test]
    fn a_censored_draw_reads_the_nearest_observed_day_of_its_phase() {
        let mut s = some(&(0..30).map(|i| i as f64).collect::<Vec<_>>());
        s[14] = None;
        assert_eq!(
            drawn(&s, 14, 7, "i", "e").unwrap(),
            7.0,
            "a tie takes the earlier"
        );
        s[7] = None;
        assert_eq!(
            drawn(&s, 14, 7, "i", "e").unwrap(),
            21.0,
            "nearest of the phase"
        );
        assert_eq!(drawn(&s, 7, 7, "i", "e").unwrap(), 0.0);
    }

    #[test]
    fn a_censored_draw_with_no_day_of_its_phase_reads_the_nearest_day() {
        let mut s = some(&(0..10).map(|i| i as f64).collect::<Vec<_>>());
        s[3] = None;
        assert_eq!(drawn(&s, 3, 7, "i", "e").unwrap(), 2.0);
    }

    #[test]
    fn an_entity_never_observed_is_refused() {
        let s = vec![None; 10];
        let e = drawn(&s, 3, 7, "i", "e").unwrap_err();
        assert!(e.why.contains("no observed"), "{}", e.why);
    }
}
