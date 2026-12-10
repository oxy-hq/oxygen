//! A decision module written in Rust behind the app-core seam: the restock policy and its
//! coded business logic over the real wire, a `sampler`, and the two loaders. It counts its
//! batched calls, records every open request, and can throw, pause or sleep on cue. Its
//! terminator stops it as the isolate's does: every later call answers `Gone`.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use oxy_decision_wire::wire::{AnswerBuilder, decode_batch};
use oxy_surface_core::decision_seam::{
    DecisionCallError, DecisionHostError, DecisionModuleHost, DecisionModuleSession,
    OpenDecisionModule, OpenedModule,
};
use serde_json::{Value, json};

pub const MODULE_HASH: &str = "fake-module-sha256";

/// What the module does, shared by every session the host opens.
#[derive(Default)]
pub struct Script {
    /// Batched calls answered so far (policy and businessLogic).
    pub calls: AtomicUsize,
    pub opens: Mutex<Vec<OpenDecisionModule>>,
    /// `initialState`'s answer for the entities `A`, `B`.
    pub initial_stock: Mutex<f64>,
    /// `businessLogic` throws at this step, naming this batch row.
    pub throw_at: Option<(usize, usize)>,
    /// On this batched call (1-based): tell the test, then wait for it to say go.
    pub pause_on: Option<(usize, Mutex<Sender<()>>, Mutex<Receiver<()>>)>,
    /// On the first `initialState` call, after reading the stock: tell the test, then wait
    /// for it to say go. Later calls do not pause.
    pub initial_pause: Option<(Mutex<Sender<()>>, Mutex<Receiver<()>>)>,
    /// `initialState` calls answered so far.
    pub initial_calls: AtomicUsize,
    /// On this batched call (1-based): sleep this long.
    pub sleep_on: Option<(usize, Duration)>,
    /// `currentParameters` takes this long, as a loader reading a store does; stopped
    /// meanwhile, it answers `Terminated`.
    pub loader_delay: Option<Duration>,
    /// Every loader call, with its arguments.
    pub loader_args: Mutex<Vec<(String, Value)>>,
    /// Every forecast series the policy was handed, by name, as last seen.
    pub seen_forecast: Mutex<std::collections::BTreeMap<String, Vec<f64>>>,
}

impl Script {
    pub fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

pub struct FakeHost(pub Arc<Script>);

#[async_trait::async_trait]
impl DecisionModuleHost for FakeHost {
    async fn open(&self, req: OpenDecisionModule) -> Result<OpenedModule, DecisionHostError> {
        self.0.opens.lock().unwrap().push(req);
        Ok(OpenedModule {
            session: Box::new(FakeSession {
                script: self.0.clone(),
                stopped: Arc::default(),
            }),
            module_hash: MODULE_HASH.to_string(),
        })
    }
}

struct FakeSession {
    script: Arc<Script>,
    /// Set by the terminator, for this session only.
    stopped: Arc<AtomicBool>,
}

fn pack(columns: &[(&str, &str, Vec<f64>)]) -> (String, Vec<u8>) {
    let mut a = AnswerBuilder::new();
    for (group, field, values) in columns {
        a.column(group, field, values);
    }
    a.finish()
}

impl FakeSession {
    fn alive(&self) -> Result<(), DecisionCallError> {
        match self.stopped.load(Ordering::SeqCst) {
            true => Err(DecisionCallError::Gone),
            false => Ok(()),
        }
    }

    fn cue(&self, n: usize) {
        if let Some((at, reached, go)) = &self.script.pause_on
            && *at == n
        {
            reached.lock().unwrap().send(()).unwrap();
            go.lock().unwrap().recv().unwrap();
        }
        if let Some((at, d)) = self.script.sleep_on
            && at == n
        {
            std::thread::sleep(d);
        }
    }
}

impl DecisionModuleSession for FakeSession {
    fn call(
        &mut self,
        export: &str,
        header: String,
        data: Vec<u8>,
    ) -> Result<(String, Vec<u8>), DecisionCallError> {
        self.alive()?;
        let n = self.script.calls.fetch_add(1, Ordering::SeqCst) + 1;
        self.cue(n);
        let (header, columns) = decode_batch(&header, &data).expect("the batch decodes");
        let t = header.t as usize;
        let g = columns.into_groups();
        if export == "restockPolicy" {
            if let Some(f) = g.get("forecast") {
                let mut seen = self.script.seen_forecast.lock().unwrap();
                seen.extend(f.iter().map(|(k, v)| (k.clone(), v.clone())));
            }
            let ship = (g["parameters"]["ship_qty"].iter())
                .map(|q| if t == 0 { *q } else { 0.0 })
                .collect();
            return Ok(pack(&[("action", "ship", ship)]));
        }
        assert_eq!(export, "businessLogic");
        if let Some((at, row)) = self.script.throw_at
            && at == t
        {
            return Err(DecisionCallError::Thrown {
                export: export.into(),
                row: Some(row),
                why: "no shelf for this sku".into(),
            });
        }
        let (ship, demand) = (&g["action"]["ship"], &g["inputs"]["demand"]);
        let mut stock = g["state"]["stock"].clone();
        let rows = ship.len();
        let (mut sold, mut unmet) = (vec![0.0; rows], vec![0.0; rows]);
        for r in 0..rows {
            stock[r] += ship[r];
            sold[r] = demand[r].min(stock[r]);
            stock[r] -= sold[r];
            unmet[r] = demand[r] - sold[r];
        }
        Ok(pack(&[
            ("state", "stock", stock),
            ("outputs", "sold", sold),
            ("outputs", "unmet", unmet),
        ]))
    }

    fn call_json(&mut self, export: &str, args: Value) -> Result<Value, DecisionCallError> {
        self.alive()?;
        (self.script.loader_args.lock().unwrap()).push((export.to_string(), args.clone()));
        if let Some(d) = self.script.loader_delay
            && export == "currentParameters"
        {
            std::thread::sleep(d);
            if self.alive().is_err() {
                return Err(DecisionCallError::Terminated);
            }
        }
        Ok(match export {
            "currentParameters" => json!({ "values": { "ship_qty": 0 } }),
            "initialState" => {
                // A backtest adds its `{ asOf }` (recorded above).
                assert_eq!(args[0], json!(["A", "B"]));
                let s = *self.script.initial_stock.lock().unwrap();
                let first = self.script.initial_calls.fetch_add(1, Ordering::SeqCst) == 0;
                if let Some((reached, go)) = &self.script.initial_pause
                    && first
                {
                    reached.lock().unwrap().send(()).unwrap();
                    go.lock().unwrap().recv().unwrap();
                }
                json!({ "state": { "stock": [s, s] } })
            }
            "sampler" => {
                let a = &args[0];
                let (scenarios, steps) = (
                    a["scenarios"].as_u64().unwrap(),
                    a["steps"].as_u64().unwrap(),
                );
                let entities = a["entities"].as_array().unwrap().len() as u64;
                // Demand 1 + scenario + entity, every step: `[scenario][entity][t]`.
                let values: Vec<f64> = (0..scenarios)
                    .flat_map(|s| {
                        (0..entities).flat_map(move |e| (0..steps).map(move |_| (1 + s + e) as f64))
                    })
                    .collect();
                json!(values)
            }
            other => panic!("unexpected loader {other}"),
        })
    }

    fn terminator(&self) -> Arc<dyn Fn() + Send + Sync> {
        let stopped = self.stopped.clone();
        Arc::new(move || stopped.store(true, Ordering::SeqCst))
    }
}
