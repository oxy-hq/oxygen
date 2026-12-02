//! Joint date-block bootstrap: inputs that share history are resampled on the same dates.

use super::InputError;
use crate::seed::date_stream;

/// `steps` history indices for one (join group, scenario), drawn as contiguous blocks.
///
/// One draw per group and scenario, on stream `("dates", group, scenario)`; every input and
/// entity in the group indexes its own history with the result, so adding either changes no
/// draw. `observable[i]` is false for a masked date, which is never emitted.
///
/// Each block starts at an observable index drawn uniformly among those where `block`
/// indices fit inside the history (if none fit, among all observable ones). It then emits
/// consecutive indices, stepping over masked ones to the next observable index. A block ends
/// after `block` emitted indices, or when it runs off the history end; either way the next
/// index comes from a fresh start draw (no wrap-around). `block` is capped at a quarter of the
/// history length (rounded down) and is at least 1.
///
/// An all-masked (or empty) history is refused. The signature carries no input or entity, so
/// the error names the group as `input` and leaves `entity` empty.
pub fn date_blocks(
    draw: Draw<'_>,
    observable: &[bool],
    steps: usize,
    block: usize,
) -> Result<Vec<usize>, InputError> {
    date_blocks_phased(draw, observable, steps, block, 1)
}

/// Which stream a draw of dates reads: one per seed, group and scenario, so two groups or
/// two scenarios never share dates by accident.
#[derive(Clone, Copy, Debug)]
pub struct Draw<'g> {
    pub seed: u64,
    pub group: &'g str,
    pub scenario: u32,
}

/// [`date_blocks`] kept in phase with a cycle of `period` steps: the index drawn for step `k`
/// past the history's end is congruent to `n + k` modulo `period` (`n` the history length),
/// so an hourly history lends each future hour a reading from the same hour of day. Each
/// block starts among the observable indices of the phase its first step needs, and a block
/// ends at a masked index instead of stepping over it (stepping would slip the phase). With
/// no observable index of that phase, the start falls back to any observable one. `period` 1
/// is [`date_blocks`] exactly: the same starts, the same stream.
pub fn date_blocks_phased(
    Draw {
        seed,
        group,
        scenario,
    }: Draw<'_>,
    observable: &[bool],
    steps: usize,
    block: usize,
    period: usize,
) -> Result<Vec<usize>, InputError> {
    let n = observable.len();
    let live: Vec<usize> = (0..n).filter(|&i| observable[i]).collect();
    if live.is_empty() {
        return Err(InputError {
            input: group.to_string(),
            entity: String::new(),
            why: "no observable dates to sample".to_string(),
        });
    }
    let period = period.max(1);
    let block = block.clamp(1, (n / 4).max(1));
    let fitting: Vec<usize> = live.iter().copied().filter(|&i| i + block <= n).collect();
    let starts = if fitting.is_empty() { &live } else { &fitting };
    let by_phase: Vec<Vec<usize>> = (0..period)
        .map(|p| starts.iter().copied().filter(|i| i % period == p).collect())
        .collect();
    let mut rng = date_stream(seed, group, scenario);
    let mut out = Vec::with_capacity(steps);
    while out.len() < steps {
        let phase = &by_phase[(n + out.len()) % period];
        let pool = if phase.is_empty() { starts } else { phase };
        let pick = ((rng.uniform() * pool.len() as f64) as usize).min(pool.len() - 1);
        let mut i = pool[pick];
        let mut emitted = 0;
        while emitted < block && out.len() < steps && i < n {
            if observable[i] {
                out.push(i);
                emitted += 1;
            } else if period > 1 {
                break;
            }
            i += 1;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::seed::date_stream;

    fn all(n: usize) -> Vec<bool> {
        vec![true; n]
    }

    #[test]
    fn same_group_same_draw_for_every_input_and_entity() {
        let obs = all(60);
        let a = date_blocks(
            Draw {
                seed: 7,
                group: "g",
                scenario: 2,
            },
            &obs,
            40,
            7,
        )
        .unwrap();
        let b = date_blocks(
            Draw {
                seed: 7,
                group: "g",
                scenario: 2,
            },
            &obs,
            40,
            7,
        )
        .unwrap();
        assert_eq!(a.len(), 40);
        assert_eq!(a, b);
        assert_ne!(
            a,
            date_blocks(
                Draw {
                    seed: 7,
                    group: "g",
                    scenario: 3
                },
                &obs,
                40,
                7
            )
            .unwrap()
        );
        assert_ne!(
            a,
            date_blocks(
                Draw {
                    seed: 7,
                    group: "h",
                    scenario: 2
                },
                &obs,
                40,
                7
            )
            .unwrap()
        );
    }

    #[test]
    fn adding_entity_keeps_paths() {
        // The stream label carries group and scenario only, so no entity or input can
        // shift a draw: the first draw of the stream equals the first draw of a fresh one.
        let first = |mut r: crate::Rng| r.uniform();
        assert_eq!(first(date_stream(9, "g", 1)), first(date_stream(9, "g", 1)));
        assert_ne!(first(date_stream(9, "g", 1)), first(date_stream(9, "g", 2)));
        let obs = all(50);
        assert_eq!(
            date_blocks(
                Draw {
                    seed: 9,
                    group: "g",
                    scenario: 1
                },
                &obs,
                30,
                5
            )
            .unwrap(),
            date_blocks(
                Draw {
                    seed: 9,
                    group: "g",
                    scenario: 1
                },
                &obs,
                30,
                5
            )
            .unwrap()
        );
    }

    #[test]
    fn masked_dates_never_drawn() {
        let obs: Vec<bool> = (0..60).map(|i| i % 5 != 0).collect();
        for sc in 0..20 {
            for i in date_blocks(
                Draw {
                    seed: 1,
                    group: "g",
                    scenario: sc,
                },
                &obs,
                80,
                6,
            )
            .unwrap()
            {
                assert!(obs[i], "drew masked index {i}");
            }
        }
    }

    #[test]
    fn blocks_are_contiguous() {
        let obs = all(100);
        let idx = date_blocks(
            Draw {
                seed: 3,
                group: "g",
                scenario: 0,
            },
            &obs,
            60,
            10,
        )
        .unwrap();
        assert_eq!(idx.len(), 60);
        for chunk in idx.chunks(10) {
            for w in chunk.windows(2) {
                assert_eq!(w[1], w[0] + 1);
            }
        }
    }

    /// An hourly history drawn in phase: the value for step `k` past the history's end comes
    /// from the same hour of day, so a lunch-hour reading never lands on a closed hour.
    #[test]
    fn phased_draw_keeps_the_hour_of_day() {
        // 30 days of hours, the history ending at 10:00 (n = 30·24 + 10), a day masked.
        let n = 30 * 24 + 10;
        let obs: Vec<bool> = (0..n).map(|i| !(240..264).contains(&i)).collect();
        for sc in 0..20 {
            let idx = date_blocks_phased(
                Draw {
                    seed: 5,
                    group: "g",
                    scenario: sc,
                },
                &obs,
                200,
                168,
                24,
            )
            .unwrap();
            assert_eq!(idx.len(), 200);
            for (k, &i) in idx.iter().enumerate() {
                assert!(obs[i], "drew masked index {i}");
                assert_eq!(i % 24, (n + k) % 24, "step {k} drew index {i}");
            }
        }
        // Period 1 is the unphased draw.
        let obs = all(60);
        assert_eq!(
            date_blocks_phased(
                Draw {
                    seed: 7,
                    group: "g",
                    scenario: 2
                },
                &obs,
                40,
                7,
                1
            )
            .unwrap(),
            date_blocks(
                Draw {
                    seed: 7,
                    group: "g",
                    scenario: 2
                },
                &obs,
                40,
                7
            )
            .unwrap()
        );
    }

    #[test]
    fn all_masked_is_refused() {
        let err = date_blocks(
            Draw {
                seed: 1,
                group: "g",
                scenario: 0,
            },
            &[false; 10],
            5,
            3,
        )
        .unwrap_err();
        assert_eq!(err.input, "g");
        assert_eq!(err.entity, "");
        assert!(
            date_blocks(
                Draw {
                    seed: 1,
                    group: "g",
                    scenario: 0
                },
                &[],
                5,
                3
            )
            .is_err()
        );
    }

    #[test]
    fn block_longer_than_history_is_capped() {
        let obs = all(8);
        // Capped at 8 / 4 = 2. Each aligned block of 2 is contiguous; two independently
        // drawn blocks may abut by chance, so a run is at most 2 blocks (4), never the
        // uncapped 8.
        for sc in 0..10 {
            let idx = date_blocks(
                Draw {
                    seed: 1,
                    group: "g",
                    scenario: sc,
                },
                &obs,
                20,
                100,
            )
            .unwrap();
            assert_eq!(idx.len(), 20);
            assert!(idx.iter().all(|&i| i < 8));
            assert!(idx.chunks(2).all(|c| c[1] == c[0] + 1), "{idx:?}");
            let (mut run, mut longest) = (1, 1);
            for w in idx.windows(2) {
                run = if w[1] == w[0] + 1 { run + 1 } else { 1 };
                longest = longest.max(run);
            }
            assert!(longest <= 4, "run of {longest} in {idx:?}");
        }
        // Block 0 is treated as 1.
        assert_eq!(
            date_blocks(
                Draw {
                    seed: 1,
                    group: "g",
                    scenario: 0
                },
                &obs,
                5,
                0
            )
            .unwrap()
            .len(),
            5
        );
    }
}
