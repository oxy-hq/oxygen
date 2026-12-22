//! Joint date-block bootstrap: inputs that share history are resampled on the same dates.

use super::InputError;
use crate::seed::date_stream;

/// `steps` history indices for one (join group, scenario), drawn as contiguous blocks.
///
/// One draw per group and scenario, on stream `("dates", group, scenario)`; every input and
/// entity in the group indexes its own history with the result, so adding either changes no
/// draw. `observable[i]` is false for a masked date, which is never emitted.
///
/// A circular block bootstrap: each block starts at an observable index drawn uniformly, then
/// emits consecutive indices, stepping over masked ones and going on from the history's start
/// when it reaches the end. So every observable date is drawn equally often, the newest as
/// much as any (blocks that had to fit drew it 1/`block` as often, DE-18). A block ends after
/// `block` emitted indices; `block` is capped at a quarter of the observable indices (rounded
/// down) and is at least 1, so wrapping cannot make one block go round the whole history.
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
/// so an hourly history lends each future hour a reading from the same hour of day.
///
/// The circle is the history's last whole cycles: a block that reaches the end goes on from
/// index `n % period`, the oldest one in phase with `n`. A history under one cycle has no such
/// index, so a block ends there. A block also ends at a masked index instead of stepping over
/// it (stepping would slip the phase). [`Starts`] says where a block may begin. `period` 1 is
/// [`date_blocks`] exactly: the same starts, the same stream.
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
    let block = block.clamp(1, (live.len() / 4).max(1));
    let oldest = if n < period { 0 } else { n % period };
    let starts = Starts::new(&live, period, oldest);
    let mut rng = date_stream(seed, group, scenario);
    let mut out = Vec::with_capacity(steps);
    while out.len() < steps {
        let (pool, in_phase) = starts.pool((n + out.len()) % period);
        let pick = ((rng.uniform() * pool.len() as f64) as usize).min(pool.len() - 1);
        let end = (out.len() + if in_phase { block } else { 1 }).min(steps);
        push_block(&mut out, end, pool[pick], observable, period);
    }
    Ok(out)
}

/// Emit one block from `start` (an observable index), until `out` holds `end` indices or the
/// block cannot go on in phase.
fn push_block(out: &mut Vec<usize>, end: usize, start: usize, observable: &[bool], period: usize) {
    let mut at = Some(start);
    while let Some(i) = at.filter(|_| out.len() < end) {
        if observable[i] {
            out.push(i);
        } else if period > 1 {
            return;
        }
        at = index_after(i, observable.len(), period);
    }
}

/// The index after `i` on the circle of the last whole cycles of `n` steps. The end of a
/// history under one cycle has none.
fn index_after(i: usize, n: usize, period: usize) -> Option<usize> {
    if i + 1 < n {
        Some(i + 1)
    } else {
        (n >= period).then_some(n % period)
    }
}

/// Where a block may start, by the phase its first step needs.
struct Starts<'a> {
    live: &'a [usize],
    by_phase: Vec<Vec<usize>>,
}

impl<'a> Starts<'a> {
    /// For each phase, the observable indices of the whole cycles (from `oldest` on), or,
    /// when they have none, of the partial cycle before them.
    fn new(live: &'a [usize], period: usize, oldest: usize) -> Self {
        let (partial, whole) = live.split_at(live.partition_point(|&i| i < oldest));
        let mut by_phase = vec![Vec::new(); period];
        for &i in whole {
            by_phase[i % period].push(i);
        }
        for &i in partial {
            // The partial cycle holds each phase at most once.
            if by_phase[i % period].is_empty() {
                by_phase[i % period].push(i);
            }
        }
        Self { live, by_phase }
    }

    /// The starts for `phase`, and whether they are in phase. A phase observed nowhere takes
    /// any observable index, for that one step: a longer block would carry the slip along.
    fn pool(&self, phase: usize) -> (&[usize], bool) {
        match self.by_phase[phase].as_slice() {
            [] => (self.live, false),
            pool => (pool, true),
        }
    }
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
                assert_eq!(w[1], (w[0] + 1) % 100);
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

    fn sc(scenario: u32) -> Draw<'static> {
        Draw {
            seed: 11,
            group: "g",
            scenario,
        }
    }

    /// How often each index is drawn over many scenarios, as a multiple of the even share.
    fn shares(obs: &[bool], steps: usize, block: usize, period: usize) -> Vec<f64> {
        let mut hits = vec![0.0; obs.len()];
        let scenarios = 20_000;
        for s in 0..scenarios {
            for i in date_blocks_phased(sc(s), obs, steps, block, period).unwrap() {
                hits[i] += 1.0;
            }
        }
        let live = obs.iter().filter(|o| **o).count() as f64;
        let even = f64::from(scenarios) * steps as f64 / live;
        hits.iter().map(|h| h / even).collect()
    }

    /// The newest day carries the same weight as a middle one. Blocks that could not wrap
    /// drew it 1/7 as often, because only the last start reached it (DE-18).
    #[test]
    fn every_observable_date_is_drawn_equally_often() {
        for (i, share) in shares(&all(28), 28, 7, 1).iter().enumerate() {
            assert!((0.93..1.07).contains(share), "day {i}: {share}");
        }
        // Stepping over masked days keeps it even among the rest.
        let obs: Vec<bool> = (0..40).map(|i| i % 5 != 3).collect();
        for (i, share) in shares(&obs, 28, 7, 1).iter().enumerate() {
            let want = if obs[i] { 0.93..1.07 } else { -0.1..0.1 };
            assert!(want.contains(share), "day {i}: {share}");
        }
    }

    /// The same on an hourly history that ends mid-day: even over its last whole days.
    #[test]
    fn every_hour_of_the_whole_days_is_drawn_equally_often() {
        // 4 days and 10 hours; the 10 oldest hours are the partial day. (Blocks of a whole
        // day would all start at 10:00 and end with the history, wrapping or not.)
        for (i, share) in shares(&all(106), 96, 20, 24).iter().enumerate() {
            let want = if i < 10 { -0.1..0.1 } else { 0.99..1.21 };
            assert!(want.contains(share), "hour {i}: {share}");
        }
    }

    /// 28 hours of history: 22:00 and 23:00 were read once, too near the end for a whole
    /// block. A step that needs them reads them, not another hour (DE-18).
    #[test]
    fn a_short_history_keeps_the_hour_of_day() {
        let n = 28;
        for s in 0..200 {
            let idx = date_blocks_phased(sc(s), &all(n), 48, 24, 24).unwrap();
            for (k, &i) in idx.iter().enumerate() {
                assert_eq!(i % 24, (n + k) % 24, "scenario {s}, step {k} drew {i}");
            }
        }
    }

    /// Only the oldest, partial day has a reading of 02:00: it is used before another hour.
    #[test]
    fn the_partial_day_serves_an_hour_the_whole_days_lack() {
        let n = 10 * 24 + 5;
        let obs: Vec<bool> = (0..n).map(|i| i % 24 != 2 || i == 2).collect();
        for s in 0..50 {
            let idx = date_blocks_phased(sc(s), &obs, 72, 24, 24).unwrap();
            for (k, &i) in idx.iter().enumerate() {
                assert!(obs[i], "drew masked index {i}");
                assert_eq!(i % 24, (n + k) % 24, "scenario {s}, step {k} drew {i}");
            }
        }
    }

    /// An hour with no reading anywhere takes some other hour's, for that step alone: the
    /// steps after it are back in phase. The history may be shorter than a day.
    #[test]
    fn an_hour_never_read_costs_only_its_own_step() {
        let masked_hour: Vec<bool> = (0..240).map(|i| i % 24 != 3).collect();
        for obs in [masked_hour, all(20)] {
            let n = obs.len();
            let read = |h: usize| (0..n).any(|i| obs[i] && i % 24 == h);
            for s in 0..200 {
                let idx = date_blocks_phased(sc(s), &obs, 72, 24, 24).unwrap();
                for (k, &i) in idx.iter().enumerate() {
                    assert!(obs[i], "drew masked index {i}");
                    let hour = (n + k) % 24;
                    assert!(
                        i % 24 == hour || !read(hour),
                        "scenario {s}, step {k} needs {hour}:00, drew {i}"
                    );
                }
            }
        }
    }

    /// The cap is a quarter of what was observed, so a wrapping block over a mostly masked
    /// history cannot go round the few dates left and draw them all every time.
    #[test]
    fn a_mostly_masked_history_caps_the_block_at_what_was_observed() {
        let obs: Vec<bool> = (0..80).map(|i| i % 10 == 0).collect(); // 8 of 80
        let varied = (0..50).any(|s| {
            let mut idx = date_blocks(sc(s), &obs, 8, 20).unwrap();
            idx.sort_unstable();
            idx.dedup();
            idx.len() < 8
        });
        assert!(varied, "every scenario drew the whole history");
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
        // Capped at 8 / 4 = 2. Each aligned block of 2 is contiguous (round the end), and a
        // fresh start follows every one: no boundary between blocks is contiguous in all the
        // scenarios, as it would be inside a longer block.
        let mut redrawn = [false; 9];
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
            assert!(idx.chunks(2).all(|c| c[1] == (c[0] + 1) % 8), "{idx:?}");
            for (b, seen) in redrawn.iter_mut().enumerate() {
                *seen |= idx[2 * b + 2] != (idx[2 * b + 1] + 1) % 8;
            }
        }
        assert_eq!(redrawn, [true; 9]);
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
