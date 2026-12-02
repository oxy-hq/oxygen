//! The seeds a decision module's randomness restarts from on every call.
//!
//! Both generators are `mulberry32` (in `bootstrap.js`), restarted per call —
//! rather than continuing one stream — so a call's draws do not depend on
//! which calls ran before it on the same isolate, and a resumed run (which
//! skips finished batches) draws exactly what the first attempt drew.
//!
//! - **`batch.random(row)`** in a batched export (`policy`, `businessLogic`):
//!   one stream per row, seeded by [`RowDraws::seeds`] from (run seed, export,
//!   `t`, the row's entity key, its scenario id). Nothing about the row's
//!   candidate or its place in the batch goes in, so paired candidates draw
//!   the same numbers and the batch split changes none (review M3). Bare
//!   `Math.random` refuses there: one call computes every row, so a shared
//!   stream would hand a row whatever its batch position left it.
//! - **`Math.random`** in a loader call (`initialState`, `currentParameters`,
//!   `sampler`) and at the module's top level: [`call_seed`].
//!
//! # `call_seed`
//!
//! **The hash is part of a run's reproducibility, so it must never change**
//! for the life of stored runs: 64-bit FNV-1a over
//!
//! ```text
//! seed as 8 little-endian bytes ‖ export name as UTF-8 ‖ 0xFF ‖ t as 8 little-endian IEEE-754 bytes
//! ```
//!
//! (`-0.0` is taken as `0.0`; `0xFF` never occurs in UTF-8, so it separates
//! the name from `t` unambiguously), folded to 32 bits as `lo ^ hi`.

use super::transport::RowKeys;

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

pub(super) fn call_seed(seed: u64, export: &str, t: f64) -> u32 {
    let t = if t == 0.0 { 0.0 } else { t };
    let bytes = seed
        .to_le_bytes()
        .into_iter()
        .chain(export.bytes())
        .chain([0xFF])
        .chain(t.to_bits().to_le_bytes());
    let h = bytes.fold(FNV_OFFSET, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(FNV_PRIME)
    });
    (h ^ (h >> 32)) as u32
}

/// FNV-1a, continued from `h`.
fn fnv(h: u64, bytes: &[u8]) -> u64 {
    bytes
        .iter()
        .fold(h, |h, &b| (h ^ u64::from(b)).wrapping_mul(FNV_PRIME))
}

/// The high 32 bits of `oxy_simulation::Rng::new(state)`'s first output
/// (one splitmix64 step).
fn first_u32(state: u64) -> u32 {
    let mut z = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    ((z ^ (z >> 31)) >> 32) as u32
}

/// What one batched call's `batch.random(row)` is seeded from, parked with the
/// batch and turned into seeds only if the module draws.
#[derive(Debug, Clone)]
pub(crate) struct RowDraws {
    pub seed: u64,
    pub export: String,
    pub t: f64,
    pub keys: RowKeys,
}

impl RowDraws {
    /// One seed per (scenario, entity), scenario-major (`[s · E + e]`), which
    /// is row `r`'s at `r % (S · E)` for every candidate.
    ///
    /// **Part of a run's reproducibility, so it must never change.** It is
    /// `oxy_decision::seed::module_stream(seed, export, t, entity, scenario)`'s
    /// first draw, high 32 bits: `Rng::stream` over the label
    /// `module/{export}/{t}/{entity}/{scenario}` (FNV-1a of the label XOR the
    /// seed, one splitmix64 step), with `t` printed as an integer (`-0` as
    /// `0`). The label's FNV is shared up to each entity rather than rehashed
    /// per row; the test below holds it to that function.
    pub(crate) fn seeds(&self) -> Vec<u32> {
        let t = if self.t == 0.0 { 0.0 } else { self.t };
        let prefix = fnv(
            FNV_OFFSET,
            format!("module/{}/{t}/", self.export).as_bytes(),
        );
        let entities: Vec<u64> = (self.keys.entities.iter())
            .map(|e| fnv(fnv(prefix, e.as_bytes()), b"/"))
            .collect();
        let mut out = Vec::with_capacity(entities.len() * self.keys.scenarios.len());
        for scenario in &self.keys.scenarios {
            let digits = scenario.to_string();
            for &h in &entities {
                out.push(first_u32(self.seed ^ fnv(h, digits.as_bytes())));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::{RowDraws, RowKeys, call_seed};

    fn draws(seed: u64, export: &str, t: f64) -> RowDraws {
        RowDraws {
            seed,
            export: export.into(),
            t,
            keys: RowKeys {
                entities: vec!["s1".into(), "s2".into()],
                scenarios: vec![5, 7],
            },
        }
    }

    #[test]
    fn decision_row_seeds_are_pinned() {
        // Computed independently (Python, the formula on `seeds`). A change here
        // changes every stored run's module draws.
        let seeds = draws(42, "policy", 3.0).seeds();
        assert_eq!(seeds.len(), 4);
        assert_eq!(seeds[3], 3_765_240_103, "scenario 7, entity s2");
        assert_eq!(draws(42, "policy", 0.0).seeds()[0], 1_610_249_858);
        assert_eq!(
            draws(42, "policy", -0.0).seeds(),
            draws(42, "policy", 0.0).seeds()
        );
    }

    #[test]
    fn decision_row_seeds_are_the_engines_module_stream() {
        // ASCII and small ids; a non-ASCII key, a key containing `/`, `u32::MAX` as a
        // scenario and a large `t` (review M3 minor 3): FNV folds the label's UTF-8 bytes,
        // and the scenario is the label's last, all-digit segment.
        let cases: [(usize, Vec<&str>, Vec<u32>); 3] = [
            (12, vec!["s1", "s2"], vec![5, 7]),
            (
                (1 << 52) + 3,
                vec!["café-münchen", "東京/渋谷", "a/b/7"],
                vec![0, u32::MAX],
            ),
            (usize::MAX >> 12, vec!["/", ""], vec![u32::MAX - 1]),
        ];
        for (t, entities, scenarios) in cases {
            let draws = RowDraws {
                seed: 42,
                export: "businessLogic".into(),
                t: t as f64,
                keys: RowKeys {
                    entities: entities.iter().map(|e| e.to_string()).collect(),
                    scenarios: scenarios.clone(),
                },
            };
            assert_eq!(t as f64 as usize, t, "t = {t} is exact as an f64");
            let seeds = draws.seeds();
            assert_eq!(seeds.len(), entities.len() * scenarios.len());
            for (s, &scenario) in scenarios.iter().enumerate() {
                for (e, entity) in entities.iter().enumerate() {
                    let mut rng =
                        oxy_decision::seed::module_stream(42, "businessLogic", t, entity, scenario);
                    let high = (rng.uniform() * 4_294_967_296.0) as u32;
                    assert_eq!(
                        seeds[s * entities.len() + e],
                        high,
                        "t {t}, scenario {scenario}, entity {entity:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn decision_call_seed_is_pinned() {
        // Computed independently (Python, the formula in the module doc). A
        // change here changes every stored run's draws.
        assert_eq!(call_seed(42, "policy", 3.0), 670_524_166);
        assert_eq!(call_seed(42, "policy", -0.0), call_seed(42, "policy", 0.0));
        assert_ne!(call_seed(42, "policy", 0.0), call_seed(42, "policy", 1.0));
        assert_ne!(call_seed(42, "policy", 0.0), call_seed(43, "policy", 0.0));
        assert_ne!(call_seed(42, "policy", 0.0), call_seed(42, "sampler", 0.0));
    }
}
