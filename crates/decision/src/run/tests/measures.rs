//! `measure:` metrics: the engine hands every step's rows to the caller's sink and scores
//! the totals it returns, like any other metric.

use std::cell::Cell;

use super::*;
use crate::frame::BatchShape;
use crate::metrics::MetricStep;
use crate::rows::{CellTotals, RowSink, RowSinks};
use crate::spec::{MeasureMetric, MetricSpec};

/// Sums `outputs.x` per cell, as `SUM(x)` would; counts the batches it opened.
#[derive(Default)]
struct SumX {
    opened: Cell<usize>,
    fail: bool,
}

struct Cells {
    shape: BatchShape,
    totals: CellTotals,
    fail: bool,
}

impl RowSinks for SumX {
    fn open(&self, shape: BatchShape) -> Result<Box<dyn RowSink>, String> {
        self.opened.set(self.opened.get() + 1);
        Ok(Box::new(Cells {
            shape,
            totals: CellTotals::new(),
            fail: self.fail,
        }))
    }
}

impl RowSink for Cells {
    fn step(&mut self, step: &MetricStep<'_>) -> Result<(), String> {
        if self.fail {
            return Err("the sink is broken".into());
        }
        for (row, x) in step.outputs.get("x").unwrap().iter().enumerate() {
            let (c, s, _) = self.shape.parts(row);
            *(self.totals.entry((c, s)).or_default())
                .entry("spent".into())
                .or_default() += x;
        }
        Ok(())
    }

    fn finish(self: Box<Self>) -> Result<CellTotals, String> {
        Ok(self.totals)
    }
}

/// `unit()` plus `spent: { measure: sim.x }`, which the sink computes as `m` does.
fn with_measure() -> DecisionSpec {
    let mut spec = unit();
    spec.metrics.insert(
        "spent".into(),
        MetricSpec::Measure(MeasureMetric {
            measure: "sim.x".into(),
            columns: BTreeMap::new(),
        }),
    );
    spec
}

#[test]
fn a_measure_metric_is_scored_from_the_sinks_totals() -> Result<(), DecisionError> {
    let spec = with_measure();
    let (mut m, sink) = (Knob::default(), SumX::default());
    let mut run = input(&spec, &mut m, &["a", "b"]);
    run.rows = Some(&sink);
    run.budgets.max_rows_per_batch = 7;
    let cands = [Candidate::from([("knob".to_string(), 6.0)])];
    let out = evaluate(run, &cands, false)?;
    for c in &out.candidates {
        assert_eq!(c.metrics["spent"], c.metrics["m"], "{:?}", c.candidate);
    }
    assert!(sink.opened.get() > 1, "one sink per batch");
    Ok(())
}

#[test]
fn a_measure_metric_without_a_sink_is_refused() {
    let spec = with_measure();
    let mut m = Knob::default();
    let err = evaluate(input(&spec, &mut m, &["a"]), &[], false).unwrap_err();
    let p = problems(err);
    assert!(p.iter().any(|l| l.contains("metrics.spent")), "{p:?}");
    assert_eq!(m.calls, 0, "refused before the module is called");
}

#[test]
fn a_sink_that_fails_fails_the_run() {
    let spec = with_measure();
    let (mut m, sink) = (
        Knob::default(),
        SumX {
            fail: true,
            ..SumX::default()
        },
    );
    let mut run = input(&spec, &mut m, &["a"]);
    run.rows = Some(&sink);
    let err = evaluate(run, &[], false).unwrap_err();
    assert!(
        matches!(&err, DecisionError::Measures(why) if why.contains("broken")),
        "{err:?}"
    );
}

#[test]
fn a_measure_metric_with_per_entity_parameters_is_refused() {
    let mut spec = with_measure();
    spec.per_entity.insert("knob".into());
    let (mut m, sink) = (Knob::default(), SumX::default());
    let mut run = input(&spec, &mut m, &["a"]);
    run.rows = Some(&sink);
    let p = problems(evaluate(run, &[], false).unwrap_err());
    assert!(
        p.iter()
            .any(|l| l.contains("metrics.spent") && l.contains("per_entity")),
        "{p:?}"
    );
}
