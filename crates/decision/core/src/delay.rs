//! Delay lines: quantities in flight that arrive a whole number of steps later.
//!
//! Each line is a ring of columns, one per arrival step and one value per row, so a step takes
//! and totals them without allocating (DE-20). The ring grows to the longest lag seen, up to
//! [`MAX_SLOTS`]: a longer one waits in a sparse map until the ring reaches it, so one row with
//! a lag past the horizon does not size a column for every step up to it.

use std::collections::BTreeMap;

/// The most arrival steps a line's ring holds, a column of every row each.
const MAX_SLOTS: usize = 64;

/// Nothing scheduled. Adding -0.0 changes no value, not even the sign of a zero, so empty
/// slots drop out of a sum; [`Line::put`] never stores one for a scheduled quantity.
const EMPTY: f64 = -0.0;

/// A schedule that cannot be honoured: lag 0, an unknown line or a row out of range.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("delay line `{line}` row {row}: cannot schedule with lag {lag}")]
pub struct DelayError {
    pub line: String,
    pub row: usize,
    /// The lag as the caller saw it (before conversion to whole steps).
    pub lag: f64,
}

/// One line's quantities in flight.
#[derive(Clone, PartialEq, Debug)]
struct Line {
    rows: usize,
    /// The first step not taken yet.
    next: usize,
    /// How many arrival steps `ring` holds: `next..next + slots`.
    slots: usize,
    /// `[(arrival % slots) * rows + row]`, same-step quantities summed.
    ring: Vec<f64>,
    /// `(arrival, row)` to quantity, for arrivals from `next + slots` on.
    late: BTreeMap<(usize, usize), f64>,
}

impl Line {
    fn new(rows: usize) -> Self {
        Self {
            rows,
            next: 0,
            slots: 0,
            ring: Vec::new(),
            late: BTreeMap::new(),
        }
    }

    /// Add `qty` at step `arrival`; one already past arrives at the next take.
    fn put(&mut self, arrival: usize, row: usize, qty: f64) {
        let arrival = arrival.max(self.next);
        let ahead = arrival - self.next;
        if ahead >= MAX_SLOTS {
            *self.late.entry((arrival, row)).or_insert(0.0) += qty;
            return;
        }
        if ahead >= self.slots {
            self.grow(ahead + 1);
        }
        // `+ 0.0`: a quantity of -0.0 is stored as 0.0, so it is not taken for an empty slot.
        self.ring[column(arrival, self.slots, self.rows)][row] += qty + 0.0;
    }

    /// Hold `slots` arrival steps, keeping what is in flight.
    fn grow(&mut self, slots: usize) {
        let mut ring = vec![EMPTY; slots * self.rows];
        for arrival in self.next..self.next + self.slots {
            ring[column(arrival, slots, self.rows)]
                .copy_from_slice(&self.ring[column(arrival, self.slots, self.rows)]);
        }
        (self.slots, self.ring) = (slots, ring);
    }

    /// Everything arriving at or before `now`, per row, removed; earliest first, so a sum
    /// rounds the same however the quantities are stored.
    fn take(&mut self, now: usize, due: &mut [f64]) {
        due.fill(EMPTY);
        while self.next <= now {
            if self.slots > 0 {
                let column = &mut self.ring[column(self.next, self.slots, self.rows)];
                for (d, q) in due.iter_mut().zip(column) {
                    *d += std::mem::replace(q, EMPTY);
                }
            }
            self.next += 1;
            self.admit();
        }
    }

    /// Move what the ring can now reach out of `late`. Until then every quantity for that
    /// step went to `late` too, so its slot is empty and each one lands whole.
    fn admit(&mut self) {
        while let Some(first) = self.late.first_entry() {
            let (arrival, row) = *first.key();
            if arrival - self.next >= MAX_SLOTS {
                return;
            }
            let qty = first.remove();
            self.put(arrival, row, qty);
        }
    }

    /// Everything still in flight, per row, earliest arrival first.
    fn total(&self, pending: &mut [f64]) {
        pending.fill(EMPTY);
        for arrival in self.next..self.next + self.slots {
            let column = &self.ring[column(arrival, self.slots, self.rows)];
            pending.iter_mut().zip(column).for_each(|(p, q)| *p += q);
        }
        for ((_, row), q) in &self.late {
            pending[*row] += q;
        }
    }
}

/// Where a ring of `slots` columns keeps `arrival`'s.
fn column(arrival: usize, slots: usize, rows: usize) -> std::ops::Range<usize> {
    let at = (arrival % slots) * rows;
    at..at + rows
}

/// Every delay line of a batch.
#[derive(Clone, PartialEq, Debug)]
pub struct DelayLines {
    rows: usize,
    lines: BTreeMap<String, Line>,
}

impl DelayLines {
    pub fn new(lines: &[String], rows: usize) -> Self {
        let lines = (lines.iter()).map(|l| (l.clone(), Line::new(rows)));
        Self {
            rows,
            lines: lines.collect(),
        }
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
        let to = (self.lines.get_mut(line)).filter(|_| lag > 0 && row < self.rows);
        let to = to.ok_or_else(|| DelayError {
            line: line.to_string(),
            row,
            lag: lag as f64,
        })?;
        to.put(now + lag, row, qty);
        Ok(())
    }

    /// Per row, everything with arrival step <= `now`, removed. Unknown line: all zeros.
    pub fn take_arrivals(&mut self, line: &str, now: usize) -> Vec<f64> {
        let mut due = vec![0.0; self.rows];
        self.take_arrivals_into(line, now, &mut due);
        due
    }

    /// [`Self::take_arrivals`] into `due`, one value per row.
    pub(crate) fn take_arrivals_into(&mut self, line: &str, now: usize, due: &mut [f64]) {
        match self.lines.get_mut(line) {
            Some(l) => l.take(now, due),
            None => due.fill(0.0),
        }
    }

    /// Per row, the total still in flight. Unknown line: all zeros.
    pub fn pending(&self, line: &str) -> Vec<f64> {
        let mut pending = vec![0.0; self.rows];
        self.pending_into(line, &mut pending);
        pending
    }

    /// [`Self::pending`] into `pending`, one value per row.
    pub(crate) fn pending_into(&self, line: &str, pending: &mut [f64]) {
        match self.lines.get(line) {
            Some(l) => l.total(pending),
            None => pending.fill(0.0),
        }
    }
}

#[cfg(test)]
mod tests;
