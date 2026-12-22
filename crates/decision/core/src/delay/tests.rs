use oxy_simulation::Rng;

use super::*;

#[test]
fn a_shipment_arrives_after_its_lag() {
    let mut d = DelayLines::new(&["in_transit".into()], 1);
    d.schedule("in_transit", 0, 150.0, 0, 8).unwrap();
    for now in 0..8 {
        assert_eq!(d.take_arrivals("in_transit", now), [0.0]);
        assert_eq!(d.pending("in_transit"), [150.0]);
    }
    assert_eq!(d.take_arrivals("in_transit", 8), [150.0]);
    assert_eq!(d.pending("in_transit"), [0.0]);
}

#[test]
fn a_schedule_it_cannot_hold_is_refused() {
    let mut d = DelayLines::new(&["l".into()], 1);
    for (line, row, lag) in [("l", 0, 0), ("l", 1, 1), ("ghost", 0, 1)] {
        assert!(d.schedule(line, row, 1.0, 0, lag).is_err(), "{line} {row}");
    }
}

/// A lag far past any horizon stays pending, and costs one entry rather than a ring that long.
#[test]
fn a_lag_that_never_lands_sizes_no_ring() {
    let mut d = DelayLines::new(&["l".into()], 2);
    d.schedule("l", 1, 5.0, 0, 1_000_000_000_000).unwrap();
    d.schedule("l", 0, 2.0, 0, 3).unwrap();
    assert_eq!(d.take_arrivals("l", 3), [2.0, 0.0]);
    assert_eq!(d.pending("l"), [0.0, 5.0]);
    assert!(d.lines["l"].slots <= MAX_SLOTS);
}

/// How delay lines were kept before the ring (DE-20): per row, arrival step to quantity.
struct Maps(Vec<BTreeMap<usize, f64>>);

impl Maps {
    fn schedule(&mut self, row: usize, qty: f64, now: usize, lag: usize) {
        *self.0[row].entry(now + lag).or_insert(0.0) += qty;
    }

    fn take(&mut self, now: usize) -> Vec<f64> {
        let take = |m: &mut BTreeMap<usize, f64>| {
            let later = m.split_off(&(now + 1));
            std::mem::replace(m, later).values().sum()
        };
        self.0.iter_mut().map(take).collect()
    }

    fn pending(&self) -> Vec<f64> {
        self.0.iter().map(|m| m.values().sum()).collect()
    }
}

fn bits(xs: &[f64]) -> Vec<u64> {
    xs.iter().map(|x| x.to_bits()).collect()
}

/// Random schedules (short and long lags, both sides of [`MAX_SLOTS`]; several to one step;
/// negative, zero and -0.0 quantities; skipped steps) agree with the maps bit for bit.
#[test]
fn the_ring_agrees_with_the_maps_bit_for_bit() {
    const ROWS: usize = 3;
    for seed in 0..60 {
        let mut rng = Rng::new(seed);
        let mut below = |n: usize| ((rng.uniform() * n as f64) as usize).min(n - 1);
        let longest = [4, 20, MAX_SLOTS, MAX_SLOTS + 2, 3 * MAX_SLOTS][below(5)];
        let mut ring = DelayLines::new(&["l".into()], ROWS);
        let mut maps = Maps(vec![BTreeMap::new(); ROWS]);
        for now in 0..5 * MAX_SLOTS {
            if below(8) > 0 {
                let (got, want) = (ring.take_arrivals("l", now), maps.take(now));
                assert_eq!(bits(&got), bits(&want), "arrivals, seed {seed} t {now}");
            }
            for _ in 0..below(6) {
                let (row, lag) = (below(ROWS), below(longest) + 1);
                let qty = [0.1, 0.7, -0.3, 1e9, 0.0, -0.0][below(6)] * (1 + below(9)) as f64;
                ring.schedule("l", row, qty, now, lag).unwrap();
                maps.schedule(row, qty, now, lag);
            }
            let (got, want) = (ring.pending("l"), maps.pending());
            assert_eq!(bits(&got), bits(&want), "pending, seed {seed} t {now}");
        }
    }
}
