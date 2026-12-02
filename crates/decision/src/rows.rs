//! The simulated rows of a batch, handed to the caller every step, for `measure:` metrics.
//!
//! A `measure:` metric names a semantic-model measure. The engine has no SQL, so it does not
//! compute one: it hands every step's rows to a [`RowSink`] the caller opened for the batch,
//! and after the last step takes back each such metric's total per candidate and scenario.
//! The platform's sink runs the measure itself over those rows (`api-decision`'s
//! `measures`).

use std::collections::BTreeMap;

use crate::frame::BatchShape;
use crate::metrics::MetricStep;

/// Per `(candidate index, scenario index)` of the batch, per `measure:` metric, its total.
pub type CellTotals = BTreeMap<(usize, usize), BTreeMap<String, f64>>;

/// One batch's rows, step by step, then the totals over them.
pub trait RowSink {
    /// Every row of one step: `step.shape.parts(row)` locates it.
    fn step(&mut self, step: &MetricStep<'_>) -> Result<(), String>;
    /// Each `measure:` metric's total for every cell of the batch.
    fn finish(self: Box<Self>) -> Result<CellTotals, String>;
}

/// Opens a [`RowSink`] for each batch the run steps.
pub trait RowSinks {
    fn open(&self, shape: BatchShape) -> Result<Box<dyn RowSink>, String>;
}
