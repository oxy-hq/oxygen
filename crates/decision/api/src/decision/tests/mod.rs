//! The engine adapter over a fake session written in Rust (no V8): the codec
//! both ways (`codec`), the loaders' JSON (`loaders`), and `sampler` feeding a
//! whole run (`adapter`). Batches and answers go through the shared wire
//! (`oxy_decision_wire::wire`), as the isolate reads them.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use oxy_decision::{Frame, parse};
use oxy_decision_wire::wire::{AnswerBuilder, RowKeys, decode_batch};
use oxy_surface_core::decision_seam::{DecisionCallError, DecisionModuleSession};
use serde_json::Value;

use super::module::SharedSession;

mod adapter;
mod backtest_rows;
mod batch_bytes;
mod codec;
mod detail;
mod detail_cap;
mod detail_rank;
mod detail_reach;
mod loaders;
mod pin_spec;
mod poll_reach;
mod prepare_bound;
mod run;
mod run_errors;
pub(super) mod sdk_contract;
mod search_trace;
mod span;
mod start_hold;
mod stored_spec;

type Groups = BTreeMap<String, BTreeMap<String, Vec<f64>>>;

/// A batch as the module sees it.
struct Seen {
    t: f64,
    shape: Value,
    keys: Option<RowKeys>,
    groups: Groups,
}

fn unpack(header: &str, data: &[u8]) -> Seen {
    let (header, columns) = decode_batch(header, data).expect("the batch decodes");
    Seen {
        t: header.t,
        shape: serde_json::to_value(&header.shape).unwrap(),
        keys: header.keys,
        groups: columns.into_groups(),
    }
}

/// An answer, packed as a module packs it.
fn pack(columns: &[(&str, &str, Vec<f64>)]) -> (String, Vec<u8>) {
    let mut a = AnswerBuilder::new();
    for (group, field, values) in columns {
        a.column(group, field, values);
    }
    a.finish()
}

type Batched = Box<dyn FnMut(&str, Seen) -> (String, Vec<u8>) + Send>;
type Json = Box<dyn FnMut(&str, Value) -> Value + Send>;

/// A module written in Rust behind the seam.
struct Fake {
    batched: Batched,
    json: Json,
    json_calls: Arc<AtomicUsize>,
}

impl DecisionModuleSession for Fake {
    fn call(
        &mut self,
        export: &str,
        h: String,
        d: Vec<u8>,
    ) -> Result<(String, Vec<u8>), DecisionCallError> {
        Ok((self.batched)(export, unpack(&h, &d)))
    }
    fn call_json(&mut self, export: &str, args: Value) -> Result<Value, DecisionCallError> {
        self.json_calls.fetch_add(1, Ordering::SeqCst);
        Ok((self.json)(export, args))
    }
    fn terminator(&self) -> Arc<dyn Fn() + Send + Sync> {
        Arc::new(|| {})
    }
}

fn session(batched: Batched, json: Json) -> (SharedSession, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let fake = Fake {
        batched,
        json,
        json_calls: calls.clone(),
    };
    (
        RefCell::new(Box::new(fake) as Box<dyn DecisionModuleSession>),
        calls,
    )
}

fn no_json() -> Json {
    Box::new(|e, _| panic!("unexpected loader call {e}"))
}

const SPEC: &str = r#"
name: restock
module: functions/restock.decision.ts
entities: { topic: skus, key: sku }
horizon: { step: day, length: 12 }
scenarios: 3
seed: 7
inputs:
  demand: { source: custom }
  lead_days: { source: custom }
state:
  warehouse: number
  fba_stock: number
  in_transit: delay
history: { length: 2, series: [sold] }
policies:
  - export: restockPolicy
parameters:
  ship_qty: { type: int, min: 0, max: 500, default: 0 }
  express: { type: bool, default: false }
  mode: { type: enum, values: [sea, air], default: sea }
outputs: [sold, unmet]
metrics:
  lost: { sum: "unmet" }
goal:
  minimize: "p50(lost)"
"#;

fn spec() -> oxy_decision::DecisionSpec {
    parse(SPEC).unwrap()
}

fn frame(rows: usize, cols: &[(&str, Vec<f64>)]) -> Frame {
    let mut f = Frame::new(rows);
    cols.iter()
        .for_each(|(n, c)| f.insert(n, c.clone()).unwrap());
    f
}

/// A finished optimize run's poll view, for tests outside this module.
pub(super) fn poll_view() -> super::read::RunView {
    poll_reach::view()
}
