//! Delay lines: quantities in flight that arrive a whole number of steps later.

use std::collections::BTreeMap;

/// A schedule that cannot be honoured: lag 0, an unknown line or a row out of range.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("delay line `{line}` row {row}: cannot schedule with lag {lag}")]
pub struct DelayError {
    pub line: String,
    pub row: usize,
    /// The lag as the caller saw it (before conversion to whole steps).
    pub lag: f64,
}

/// Per line, per row: arrival step to quantity (same-step quantities are summed).
#[derive(Clone, PartialEq, Debug)]
pub struct DelayLines {
    rows: usize,
    lines: BTreeMap<String, Vec<BTreeMap<usize, f64>>>,
}

impl DelayLines {
    pub fn new(lines: &[String], rows: usize) -> Self {
        let lines = lines
            .iter()
            .map(|l| (l.clone(), vec![BTreeMap::new(); rows]))
            .collect();
        Self { rows, lines }
    }

    /// Put `qty` in flight, arriving at step `now + lag`. `lag` is already rounded; 0 is refused.
    pub fn schedule(
        &mut self,
        line: &str,
        row: usize,
        qty: f64,
        now: usize,
        lag: usize,
    ) -> Result<(), DelayError> {
        let err = || DelayError {
            line: line.to_string(),
            row,
            lag: lag as f64,
        };
        if lag == 0 {
            return Err(err());
        }
        let slot = self
            .lines
            .get_mut(line)
            .and_then(|l| l.get_mut(row))
            .ok_or_else(err)?;
        *slot.entry(now + lag).or_insert(0.0) += qty;
        Ok(())
    }

    /// Per row, everything with arrival step <= `now`, removed. Unknown line: all zeros.
    pub fn take_arrivals(&mut self, line: &str, now: usize) -> Vec<f64> {
        let Some(rows) = self.lines.get_mut(line) else {
            return vec![0.0; self.rows];
        };
        rows.iter_mut()
            .map(|m| {
                let later = m.split_off(&(now + 1));
                let due: f64 = m.values().sum();
                *m = later;
                due
            })
            .collect()
    }

    /// Per row, the total still in flight. Unknown line: all zeros.
    pub fn pending(&self, line: &str) -> Vec<f64> {
        match self.lines.get(line) {
            Some(rows) => rows.iter().map(|m| m.values().sum()).collect(),
            None => vec![0.0; self.rows],
        }
    }
}

#[cfg(test)]
mod tests {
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
    fn zero_lag_is_refused() {
        assert!(
            DelayLines::new(&["l".into()], 1)
                .schedule("l", 0, 1.0, 0, 0)
                .is_err()
        );
    }
}
