//! Kitchen staffing end to end on generated hourly orders: an hourly `projection` feeds a
//! policy that staffs each open hour to a forecast quantile and calls a cut when the last
//! hour ran slow; the search picks the quantile and the cut threshold. Three stores of
//! different size, closed outside 11:00 to 20:59, as in `hourly.rs`.

use oxy_decision::module::{BusinessLogicBatch, BusinessLogicOut, ModuleError, PolicyBatch};
use oxy_decision::{
    Budgets, Frame, InitialState, InputSource, Module, NoHooks, RunInput, optimize,
};

use chrono::Datelike;

use super::super::super::engine::seed_forecast;
use super::hourly::orders;
use super::*;

const STORES: [&str; 3] = ["midtown", "riverside", "eastside"];
/// Each store's orders as a multiple of the generated kitchen's.
const SIZE: [f64; 3] = [1.0, 0.6, 0.4];
const ORDERS_PER_HEAD: f64 = 12.0;
const MIN_HEADS: f64 = 2.0;

const FILE: &str = r#"
name: kitchen_staffing
module: functions/kitchen.decision.ts
entities: { topic: stores, key: store }
horizon: { step: hour, length: 168 }
scenarios: 20
seed: 11
quantiles: [0.5, 0.7, 0.9]
inputs:
  orders: { source: projection, measure: pos.orders, time_dimension: pos.hour, floor: 0 }
state: { backlog: number }
history: { length: 1, series: [orders_seen] }
policies: [{ export: staffing }]
parameters:
  staff_level: { type: int, min: 0, max: 2, default: 0 }
  cut_level: { type: int, min: 0, max: 2, default: 0 }
outputs: [heads, served, unserved, labor_hours, orders_seen]
metrics:
  labor_cost: { sum: "labor_hours * 16" }
  lost_margin: { sum: "unserved * 10" }
  cost: { sum: "labor_hours * 16 + unserved * 10" }
goal: { minimize: "p50(cost)" }
search: { budget: 20 }
"#;

fn missing(export: &str, t: usize, what: &str) -> ModuleError {
    ModuleError {
        export: export.into(),
        t,
        why: format!("missing {what}"),
        row: None,
    }
}

/// Staff each hour to the forecast quantile `staff_level` picks (p50, p70, p90); a closed hour (the
/// forecast is 0) gets nobody. Cut a head when the last hour's orders fell more than
/// 20% × `cut_level` under its median forecast (level 0: never cut).
struct Kitchen;

impl Module for Kitchen {
    fn policy(&mut self, export: &str, b: &PolicyBatch<'_>) -> Result<Frame, ModuleError> {
        let f = b.forecast.ok_or_else(|| missing(export, b.t, "forecast"))?;
        let param = |n: &str| b.parameters.get(n).ok_or_else(|| missing(export, b.t, n));
        let (level, cut_level) = (param("staff_level")?, param("cut_level")?);
        let seen =
            (b.history.series.get("orders_seen")).ok_or_else(|| missing(export, b.t, "history"))?;
        let series = |q: f64| {
            let name = format!("orders.p{}", q as u32);
            f.series
                .get(&name)
                .ok_or_else(|| missing(export, b.t, &name))
        };
        let median = series(50.0)?;
        let rows = b.shape.rows();
        let mut heads = Vec::with_capacity(rows);
        for r in 0..rows {
            let (_, _, e) = b.shape.parts(r);
            let at = |s: &[f64], t: usize| s[e * f.steps + t];
            let want = at(series(50.0 + 20.0 * level[r])?, b.t);
            let cut = 20.0 * cut_level[r];
            let mut h = match want > 0.5 {
                true => MIN_HEADS.max((want / ORDERS_PER_HEAD).ceil()),
                false => 0.0,
            };
            let slow = b.t > 0 && seen[r] < at(median, b.t - 1) * (1.0 - cut / 100.0) && cut > 0.0;
            if slow && h > MIN_HEADS {
                h -= 1.0;
            }
            heads.push(h);
        }
        let mut out = Frame::new(rows);
        out.insert("heads", heads).unwrap();
        Ok(out)
    }

    fn business_logic(
        &mut self,
        export: &str,
        b: &BusinessLogicBatch<'_>,
    ) -> Result<BusinessLogicOut, ModuleError> {
        let get = |f: &Frame, n: &str| {
            f.get(n)
                .map(<[f64]>::to_vec)
                .ok_or_else(|| missing(export, b.t, n))
        };
        let (backlog, heads, orders) = (
            get(b.state, "backlog")?,
            get(b.actions, "heads")?,
            get(b.inputs, "orders")?,
        );
        let n = b.shape.rows();
        let (mut next, mut out) = (Frame::new(n), Frame::new(n));
        let mut cols: BTreeMap<&str, Vec<f64>> = BTreeMap::new();
        for r in 0..n {
            let demand = orders[r] + backlog[r];
            let served = demand.min(heads[r] * ORDERS_PER_HEAD);
            let left = demand - served;
            // A third of those not served wait into the next hour; the rest walk.
            for (k, v) in [
                ("backlog", left / 3.0),
                ("heads", heads[r]),
                ("served", served),
                ("unserved", left * 2.0 / 3.0),
                ("labor_hours", heads[r]),
                ("orders_seen", orders[r]),
            ] {
                cols.entry(k).or_default().push(v);
            }
        }
        for (k, v) in cols {
            let into = if k == "backlog" { &mut next } else { &mut out };
            into.insert(k, v).unwrap();
        }
        Ok(BusinessLogicOut {
            state: next,
            outputs: out,
            schedule: BTreeMap::new(),
        })
    }
}

/// A standard normal from a key, deterministic: the sum of 12 hashed uniforms, less 6.
fn normal(key: u64) -> f64 {
    let mut x = key.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD1B5_4A32_D192_ED03;
    (0..12)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 11) as f64 / (1u64 << 53) as f64
        })
        .sum::<f64>()
        - 6.0
}

/// Generated orders: the kitchen's shape scaled to the store, with 12.5% day-level noise
/// (weather, events no forecast sees) and 20% hour-level noise.
fn fake() -> Fake {
    let noisy = |e: usize, t: NaiveDateTime, v: f64| {
        let day = t.date().num_days_from_ce() as u64;
        let (k, hour) = (e as u64 * 1_000_003, u64::from(chrono::Timelike::hour(&t)));
        v * (0.125 * normal(k + day)).exp() * (0.2 * normal(k + day * 24 + hour + 7_919)).exp()
    };
    let stores = STORES.iter().zip(SIZE).enumerate();
    stores.fold(Fake::default(), |f, (e, (store, size))| {
        let rows = (super::hourly::hourly(70).into_iter())
            .map(|(t, v)| (t, noisy(e, t, v * size)))
            .collect();
        f.with("pos.orders", None, store, rows)
    })
}

fn initial(forecast: Option<oxy_decision::Forecast>) -> InitialState {
    let n = STORES.len();
    let mut state = Frame::new(n);
    state.insert("backlog", vec![0.0; n]).unwrap();
    let last = orders(as_of() - Duration::hours(1));
    let mut init = InitialState {
        state,
        attributes: Frame::new(n),
        history: BTreeMap::from([("orders_seen".to_string(), vec![vec![last]; n])]),
        forecast: None,
    };
    seed_forecast(&mut init, forecast);
    init
}

#[tokio::test]
async fn kitchen_staffing_optimizes_on_an_hourly_projection() {
    let spec = parse(FILE).expect("the kitchen file parses");
    let b = built(&spec, &STORES, &fake())
        .await
        .expect("hourly sources build");
    let init = initial(b.3.clone());
    let inputs: BTreeMap<String, Box<dyn InputSource>> =
        b.0.into_iter()
            .map(|(k, v)| (k, v as Box<dyn InputSource>))
            .collect();
    let mut module = Kitchen;
    let out = optimize(
        RunInput {
            rows: None,
            spec: &spec,
            entities: ents(&STORES),
            initial: init,
            inputs,
            module: &mut module as &mut dyn Module,
            external_coefficients: BTreeMap::new(),
            current: None,
            overrides: vec![],
            entity_live: vec![],
            budgets: Budgets::default(),
            hooks: &mut NoHooks,
        },
        false,
    )
    .expect("the kitchen optimizes");

    let best = &out.top[0];
    let cost = |c: &oxy_decision::run::CandidateResult| c.metrics["cost"].quantiles["p50"].unwrap();
    eprintln!(
        "kitchen staffing: live {:?} p50 cost {:.0}; best {:?} p50 cost {:.0}",
        out.baseline.candidate,
        cost(&out.baseline),
        best.candidate,
        cost(best)
    );
    // A lost order costs $10 and a head-hour $16 for 12 orders, so staffing to the median
    // leaves money on the table: the search stays above it, and beats the live setting.
    assert!(best.candidate["staff_level"] > 0.0, "{:?}", best.candidate);
    assert!(cost(best) < cost(&out.baseline));
}
