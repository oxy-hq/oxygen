//! Columnar frames and the (candidate, scenario, entity) row layout.

use std::collections::BTreeMap;

/// How a batch of simulations maps onto rows: `(candidate * S + scenario) * E + entity`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct BatchShape {
    pub candidates: usize,
    pub scenarios: usize,
    pub entities: usize,
}

impl BatchShape {
    pub fn rows(&self) -> usize {
        self.candidates * self.scenarios * self.entities
    }

    pub fn row(&self, candidate: usize, scenario: usize, entity: usize) -> usize {
        (candidate * self.scenarios + scenario) * self.entities + entity
    }

    /// Inverse of [`BatchShape::row`]: `(candidate, scenario, entity)`.
    pub fn parts(&self, row: usize) -> (usize, usize, usize) {
        #[cfg(test)]
        PARTS_CALLS.with(|n| n.set(n.get() + 1));
        let entity = row % self.entities;
        let rest = row / self.entities;
        (rest / self.scenarios, rest % self.scenarios, entity)
    }
}

// Test-only: how many times this thread called [`BatchShape::parts`], so a test can pin
// the work a row layout costs without timing it (DE-05).
#[cfg(test)]
thread_local! {
    pub(crate) static PARTS_CALLS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// A column was inserted with the wrong number of rows.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("column `{column}` has {got} rows, expected {expected}")]
pub struct FrameError {
    pub column: String,
    pub expected: usize,
    pub got: usize,
}

/// Named `f64` columns of one common length.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Frame {
    len: usize,
    cols: BTreeMap<String, Vec<f64>>,
}

impl Frame {
    pub fn new(len: usize) -> Self {
        Self {
            len,
            cols: BTreeMap::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Insert or replace a column; its length must equal the frame's.
    pub fn insert(&mut self, name: &str, col: Vec<f64>) -> Result<(), FrameError> {
        if col.len() != self.len {
            return Err(FrameError {
                column: name.to_string(),
                expected: self.len,
                got: col.len(),
            });
        }
        match self.cols.get_mut(name) {
            Some(c) => *c = col,
            None => {
                self.cols.insert(name.to_string(), col);
            }
        }
        Ok(())
    }

    /// Column `name`, added as zeros when absent: a buffer to write a step's values into.
    pub(crate) fn column_mut(&mut self, name: &str) -> &mut [f64] {
        if !self.cols.contains_key(name) {
            self.cols.insert(name.to_string(), vec![0.0; self.len]);
        }
        self.cols.get_mut(name).expect("just added")
    }

    /// Remove column `name`, handing over its values.
    pub(crate) fn take(&mut self, name: &str) -> Option<Vec<f64>> {
        self.cols.remove(name)
    }

    /// Move `other`'s columns in, replacing any of the same name. The caller has checked
    /// that they hold one value per row.
    pub(crate) fn absorb(&mut self, mut other: Frame) {
        debug_assert!(other.cols.values().all(|c| c.len() == self.len));
        self.cols.append(&mut other.cols);
    }

    pub fn get(&self, name: &str) -> Option<&[f64]> {
        self.cols.get(name).map(Vec::as_slice)
    }

    pub fn get_mut(&mut self, name: &str) -> Option<&mut [f64]> {
        self.cols.get_mut(name).map(Vec::as_mut_slice)
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.cols.keys().map(String::as_str)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_round_trip() {
        let s = BatchShape {
            candidates: 2,
            scenarios: 3,
            entities: 4,
        };
        for r in 0..s.rows() {
            let (c, sc, e) = s.parts(r);
            assert_eq!(s.row(c, sc, e), r);
        }
        assert_eq!(s.row(1, 0, 0), 12);
    }

    #[test]
    fn a_column_of_the_wrong_length_is_refused() {
        assert_eq!(Frame::new(3).insert("x", vec![1.0]).unwrap_err().got, 1);
    }
}
