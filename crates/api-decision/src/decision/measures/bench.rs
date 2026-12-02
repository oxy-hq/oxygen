//! Wall time of a BMG-shaped optimize run with its metrics as `sum:` expressions against
//! the same metrics as `measure:` metrics evaluated in DuckDB.
//!
//! Ignored: it reads the local BMG example's data (`BMG_EXAMPLE_DIR`, the folder holding
//! `data/bmg_skus.csv`, `data/bmg_instock_daily.csv`, `data/bmg_ads_spend.csv`) and takes
//! minutes. Run it on an optimised build, or the numbers mean nothing:
//!
//! ```text
//! BMG_EXAMPLE_DIR=… cargo nextest run -p oxy-api-decision --lib -E 'test(bench)' \
//!   --run-ignored only --no-capture --config 'profile.dev.opt-level=3' \
//!   --config 'profile.dev.package."*".opt-level=3'
//! ```

use std::collections::BTreeMap;
use std::time::Instant;

use oxy_airlayer_compat::SemanticLayer;
use oxy_airlayer_compat::schema::parser::SchemaParser;
use oxy_decision::frame::Frame;
use oxy_decision::inputs::{InputError, InputSource};
use oxy_decision::module::{BusinessLogicBatch, BusinessLogicOut, ModuleError, PolicyBatch};
use oxy_decision::rows::RowSinks;
use oxy_decision::{
    Budgets, DecisionSpec, InitialState, Module, NoHooks, OptimizeResult, Rng, RunInput, optimize,
};

use super::MeasureRows;

/// BMG's `ads_replenishment` as the engine on this branch can run it: the
/// cannibalisation edge and the saturating shape come from PR 4058, so they are left out
/// (the uplift edge uses `diminishing`); demand bootstraps BMG's own in-stock days.
const SPEC: &str = r#"
name: ads_replenishment
module: functions/ads-replenishment.decision.ts
entities: { topic: bmg_reorder, key: sku }
horizon: { step: day, length: 56 }
scenarios: 100
seed: 2026
inputs: { demand: { source: custom } }
state: { fba: number, on_order: number, inbound: delay }
policies: [{ export: reorderPolicy }, { export: adsPolicy }]
parameters:
  cover_days: { type: int, min: 14, max: 70, default: 35 }
  spend_scale: { type: number, min: 0, max: 2, step: 0.25, default: 1 }
  pause_below_cover: { type: int, min: 0, max: 21, default: 0 }
causal:
  ad_uplift:
    action: ad_spend
    affects: demand
    form: multiply
    shape: diminishing
    at: 20
    carryover: 3
    lag: 0
    source: assumed
    coefficient: { low: 0.05, likely: 0.15, high: 0.3 }
outputs: [sold, unmet, spend, shipped]
business_logic:
  - "spend = ad_spend"
  - "shipped = ship"
  - "inbound.schedule(ship, after: 21);  on_order += ship"
  - "sold = min(demand, fba);  fba -= sold"
  - "unmet = demand - sold"
  - "landed = inbound.arrive();  fba += landed;  on_order -= landed"
metrics: METRICS
goal: { maximize: "p50(profit)" }
constraints: ["p90(stockout_days) <= 560"]
search: { budget: 60 }
"#;

const SUMS: &str = r#"{ profit: { sum: "sold * margin - spend" }, ad_cost: { sum: "spend" },
  lost_margin: { sum: "unmet * margin" }, stockout_days: { count_steps: "unmet > 0" } }"#;

/// The same four metrics, as measures of one view over the simulated rows.
const VIEW: &str = r#"
name: bmg_sim
table: bmg_sim
dimensions:
  - { name: sku, type: string, expr: sku }
measures:
  - { name: profit, type: sum, expr: "sold * margin - spend" }
  - { name: ad_cost, type: sum, expr: spend }
  - { name: lost_margin, type: sum, expr: "unmet * margin" }
  - { name: stockout_days, type: sum, expr: "CASE WHEN unmet > 0 THEN 1 ELSE 0 END" }
"#;

fn measures(names: &[&str]) -> String {
    let all = ["profit", "ad_cost", "lost_margin", "stockout_days"];
    let sums: BTreeMap<&str, &str> = [
        ("profit", r#"{ sum: "sold * margin - spend" }"#),
        ("ad_cost", r#"{ sum: "spend" }"#),
        ("lost_margin", r#"{ sum: "unmet * margin" }"#),
        ("stockout_days", r#"{ count_steps: "unmet > 0" }"#),
    ]
    .into();
    let each = all.iter().map(|m| match names.contains(m) {
        // Bare column names resolve to the outputs and the `margin` attribute.
        true => format!("{m}: {{ measure: bmg_sim.{m} }}"),
        false => format!("{m}: {}", sums[m]),
    });
    format!("{{ {} }}", each.collect::<Vec<_>>().join(", "))
}

struct Sku {
    key: String,
    available: f64,
    inbound: f64,
    margin: f64,
    base_spend: f64,
    days: Vec<f64>,
}

fn csv(dir: &str, name: &str) -> Vec<BTreeMap<String, String>> {
    let text = std::fs::read_to_string(format!("{dir}/data/{name}")).expect(name);
    let mut lines = text.lines();
    let head: Vec<&str> = lines.next().unwrap().split(',').collect();
    (lines.map(|l| (head.iter().map(|h| h.to_string())).zip(l.split(',').map(String::from))))
        .map(|kv| kv.collect())
        .collect()
}

fn skus(dir: &str) -> Vec<Sku> {
    let num = |r: &BTreeMap<String, String>, k: &str| r[k].parse::<f64>().unwrap_or(0.0);
    let mut days: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    for r in csv(dir, "bmg_instock_daily.csv") {
        days.entry(r["sku"].clone())
            .or_default()
            .push(num(&r, "units"));
    }
    let spend: BTreeMap<String, f64> = (csv(dir, "bmg_ads_spend.csv").iter())
        .map(|r| {
            (
                r["sku"].clone(),
                num(r, "total_cost") / num(r, "window_days").max(1.0),
            )
        })
        .collect();
    (csv(dir, "bmg_skus.csv").iter())
        .map(|r| Sku {
            key: r["sku"].clone(),
            available: num(r, "available_units"),
            inbound: num(r, "inbound_units"),
            margin: 0.3 * num(r, "avg_price"),
            base_spend: spend.get(&r["sku"]).copied().unwrap_or(0.0),
            days: days.remove(&r["sku"]).unwrap_or_else(|| vec![0.0]),
        })
        .collect()
}

/// Each day a random one of the SKU's own in-stock days.
struct Bootstrap(BTreeMap<String, Vec<f64>>);

impl InputSource for Bootstrap {
    fn path(
        &self,
        _: &str,
        entity: &str,
        _: u32,
        rng: &mut Rng,
        steps: usize,
    ) -> Result<Vec<f64>, InputError> {
        let days = &self.0[entity];
        let pick = |u: f64| days[((u * days.len() as f64) as usize).min(days.len() - 1)];
        Ok((0..steps).map(|_| pick(rng.uniform())).collect())
    }
}

/// `reorderPolicy` and `adsPolicy` as the BMG module states them: top stock up to
/// `cover_days` of average sales counting what is on order; spend the base budget ×
/// `spend_scale`, paused below `pause_below_cover` days of stock.
struct Policies;

impl Module for Policies {
    fn policy(&mut self, export: &str, b: &PolicyBatch<'_>) -> Result<Frame, ModuleError> {
        let col = |f: &Frame, n: &str| f.get(n).unwrap().to_vec();
        let (fba, on_order) = (col(b.state, "fba"), col(b.state, "on_order"));
        let avg = col(b.attributes, "avg_daily");
        let rows = fba.len();
        let mut out = Frame::new(rows);
        let values: Vec<f64> = (0..rows)
            .map(|r| {
                let p = |n: &str| b.parameters.get(n).unwrap()[r];
                let (_, _, e) = b.shape.parts(r);
                let a = avg[e % avg.len()].max(1e-9);
                match export {
                    "reorderPolicy" => (p("cover_days") * a - fba[r] - on_order[r]).max(0.0),
                    _ => match fba[r] / a < p("pause_below_cover") {
                        true => 0.0,
                        false => b.attributes.get("base_spend").unwrap()[e] * p("spend_scale"),
                    },
                }
            })
            .collect();
        let name = if export == "reorderPolicy" {
            "ship"
        } else {
            "ad_spend"
        };
        out.insert(name, values).unwrap();
        Ok(out)
    }

    fn business_logic(
        &mut self,
        e: &str,
        b: &BusinessLogicBatch<'_>,
    ) -> Result<BusinessLogicOut, ModuleError> {
        Err(ModuleError {
            export: e.into(),
            t: b.t,
            why: "declared only".into(),
            row: None,
        })
    }
}

fn initial(skus: &[Sku]) -> InitialState {
    let mut state = Frame::new(skus.len());
    state
        .insert("fba", skus.iter().map(|s| s.available).collect())
        .unwrap();
    state
        .insert("on_order", skus.iter().map(|s| s.inbound).collect())
        .unwrap();
    let mut attributes = Frame::new(skus.len());
    let avg = |s: &Sku| s.days.iter().sum::<f64>() / s.days.len() as f64;
    attributes
        .insert("margin", skus.iter().map(|s| s.margin).collect())
        .unwrap();
    attributes
        .insert("avg_daily", skus.iter().map(avg).collect())
        .unwrap();
    attributes
        .insert("base_spend", skus.iter().map(|s| s.base_spend).collect())
        .unwrap();
    InitialState {
        state,
        attributes,
        history: BTreeMap::new(),
        forecast: None,
    }
}

fn run(skus: &[Sku], spec: &DecisionSpec, rows: Option<&dyn RowSinks>) -> (f64, OptimizeResult) {
    run_capped(skus, spec, rows, 1_000_000)
}

fn run_capped(
    skus: &[Sku],
    spec: &DecisionSpec,
    rows: Option<&dyn RowSinks>,
    max_rows_per_batch: usize,
) -> (f64, OptimizeResult) {
    let demand: BTreeMap<String, Vec<f64>> = skus
        .iter()
        .map(|s| (s.key.clone(), s.days.clone()))
        .collect();
    let mut module = Policies;
    let input = RunInput {
        spec,
        entities: skus.iter().map(|s| s.key.clone()).collect(),
        initial: initial(skus),
        inputs: [(
            "demand".to_string(),
            Box::new(Bootstrap(demand)) as Box<dyn InputSource>,
        )]
        .into(),
        module: &mut module,
        external_coefficients: BTreeMap::new(),
        current: None,
        overrides: vec![],
        entity_live: Default::default(),
        budgets: Budgets {
            max_cells: 5_000_000_000,
            max_rows_per_batch,
        },
        hooks: Box::leak(Box::new(NoHooks)),
        rows,
    };
    let started = Instant::now();
    let out = optimize(input, false).expect("the run");
    (started.elapsed().as_secs_f64(), out)
}

#[test]
#[ignore = "benchmark: needs BMG_EXAMPLE_DIR and an optimised build"]
fn bench_bmg_ads_replenishment_sums_against_measures() {
    let dir = std::env::var("BMG_EXAMPLE_DIR").expect("BMG_EXAMPLE_DIR");
    let skus = skus(&dir);
    let p = SchemaParser::new();
    let layer = SemanticLayer::new(vec![p.parse_view_str(VIEW, "bmg_sim").unwrap()], None);
    let variants: [(&str, &[&str]); 3] = [
        ("all four as sum:/count_steps:", &[]),
        ("ad_cost as measure:", &["ad_cost"]),
        (
            "all four as measure:",
            &["profit", "ad_cost", "lost_margin", "stockout_days"],
        ),
    ];
    let mut base: Option<OptimizeResult> = None;
    for (label, names) in variants {
        let metrics = if names.is_empty() {
            SUMS.to_string()
        } else {
            measures(names)
        };
        let spec = oxy_decision::spec::parse(&SPEC.replace("METRICS", &metrics)).unwrap();
        let rows = MeasureRows::build(&spec, &layer).unwrap();
        let mut times = vec![];
        let mut last = None;
        for _ in 0..3 {
            let (secs, out) = run(&skus, &spec, rows.as_ref().map(|r| r as &dyn RowSinks));
            times.push(secs);
            last = Some(out);
        }
        times.sort_by(f64::total_cmp);
        let out = last.unwrap();
        println!(
            "BENCH {label}: median {:.2}s (runs {:?}); best {:?}",
            times[1],
            times,
            out.top.first().map(|c| &c.candidate)
        );
        match &base {
            None => base = Some(out),
            Some(b) => {
                // Same metrics, same seed: the measures must give the sums' answer.
                // DuckDB adds in another order, so the last digits may differ.
                close(&out.baseline.metrics, &b.baseline.metrics, label);
                let best = |r: &OptimizeResult| r.top.first().map(|c| c.candidate.clone());
                assert_eq!(best(&out), best(b), "{label}");
            }
        }
    }
}

fn close(
    a: &BTreeMap<String, oxy_decision::MetricSummary>,
    b: &BTreeMap<String, oxy_decision::MetricSummary>,
    label: &str,
) {
    let near = |x: Option<f64>, y: Option<f64>| match (x, y) {
        (Some(x), Some(y)) => (x - y).abs() <= 1e-9 * x.abs().max(y.abs()).max(1.0),
        (x, y) => x == y,
    };
    assert_eq!(
        a.keys().collect::<Vec<_>>(),
        b.keys().collect::<Vec<_>>(),
        "{label}"
    );
    for (m, sa) in a {
        let sb = &b[m];
        assert!(
            near(sa.mean, sb.mean),
            "{label}: {m} mean {:?} vs {:?}",
            sa.mean,
            sb.mean
        );
        for (q, v) in &sa.quantiles {
            assert!(
                near(*v, sb.quantiles[q]),
                "{label}: {m} {q} {v:?} vs {:?}",
                sb.quantiles[q]
            );
        }
    }
}

/// Set only on a child [`bench_peak_memory_by_batch_size`] spawned of this binary:
/// `entities,scenarios,steps,budget,max_rows_per_batch,measures[,memory_budget_mb]` for one
/// run; a memory budget sizes the batches and the sink as a run's own process does.
const MEMORY_CASE: &str = "DECISION_BENCH_MEMORY_CASE";
/// Where that child writes its `MEMCASE` line (libtest may swallow its stdout).
const MEMORY_OUT: &str = "DECISION_BENCH_MEMORY_OUT";

/// `n` synthetic SKUs, BMG-shaped: 90 days of sales each, stock, margin, ad spend.
fn synthetic(n: usize) -> Vec<Sku> {
    let mut rng = Rng::new(7);
    (0..n)
        .map(|i| Sku {
            key: format!("sku-{i:06}"),
            available: (rng.uniform() * 400.0).floor(),
            inbound: (rng.uniform() * 100.0).floor(),
            margin: 2.0 + rng.uniform() * 20.0,
            base_spend: rng.uniform() * 30.0,
            days: (0..90).map(|_| (rng.uniform() * 12.0).floor()).collect(),
        })
        .collect()
}

/// This process's peak resident bytes so far.
fn peak_rss() -> u64 {
    // SAFETY: an all-zero `rusage` is valid; `getrusage` fills it.
    let mut u: libc::rusage = unsafe { std::mem::zeroed() };
    unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut u) };
    let max = u.ru_maxrss as u64;
    // macOS reports bytes, Linux kilobytes.
    if cfg!(target_os = "macos") {
        max
    } else {
        max * 1024
    }
}

/// The bench spec at a case's size, with the `measure:` metrics or the plain sums.
fn case_spec(with_measures: bool, (scenarios, steps, budget): (usize, usize, usize)) -> String {
    let metrics = match with_measures {
        true => measures(&["profit", "ad_cost", "lost_margin", "stockout_days"]),
        false => SUMS.to_string(),
    };
    SPEC.replace("METRICS", &metrics)
        .replace("scenarios: 100", &format!("scenarios: {scenarios}"))
        .replace("length: 56", &format!("length: {steps}"))
        .replace("budget: 60", &format!("budget: {budget}"))
}

/// One case, in a fresh process so its peak is its own: prints `MEMCASE …` and exits.
#[test]
fn memory_case_entry() {
    let Ok(case) = std::env::var(MEMORY_CASE) else {
        return;
    };
    let f: Vec<&str> = case.split(',').collect();
    let n = |i: usize| f[i].parse::<usize>().unwrap();
    let (entities, scenarios, steps, budget, cap) = (n(0), n(1), n(2), n(3), n(4));
    let with_measures = f[5] == "1";
    let skus = synthetic(entities);
    let text = case_spec(with_measures, (scenarios, steps, budget));
    let spec = oxy_decision::spec::parse(&text).unwrap();
    let p = SchemaParser::new();
    let layer = SemanticLayer::new(vec![p.parse_view_str(VIEW, "bmg_sim").unwrap()], None);
    let mut rows = MeasureRows::build(&spec, &layer).unwrap();
    let mut cap = cap;
    if let Some(mb) = f.get(6).map(|v| v.parse::<u64>().unwrap() * 1024 * 1024) {
        let columns = rows.as_ref().map_or(0, MeasureRows::columns_per_row_step);
        cap = cap.min(crate::decision::caps::rows_for_memory(mb, steps, columns));
        rows = rows.map(|r| r.with_memory_limit(Some(mb / 2)));
    }
    let before = peak_rss();
    let (secs, _) = run_capped(&skus, &spec, rows.as_ref().map(|r| r as &dyn RowSinks), cap);
    let line = format!(
        "MEMCASE entities={entities} scenarios={scenarios} steps={steps} budget={budget} \
         cap={cap} measures={with_measures} peak_mb={} setup_mb={} secs={secs:.1}",
        peak_rss() / (1024 * 1024),
        before / (1024 * 1024),
    );
    std::fs::write(std::env::var(MEMORY_OUT).unwrap(), line).unwrap();
    std::process::exit(0);
}

/// Peak resident memory of one run as the batch cap, the run's size and `measure:` metrics
/// vary, each case in a process of its own. Ignored: it takes minutes.
///
/// ```text
/// cargo nextest run -p oxy-api-decision --lib -E 'test(bench_peak_memory)' \
///   --run-ignored only --no-capture
/// ```
#[test]
#[ignore = "benchmark: minutes; prints peak memory per case"]
fn bench_peak_memory_by_batch_size() {
    let cases = std::env::var("DECISION_BENCH_MEMORY_CASES").unwrap_or_else(|_| {
        [
            "2000,100,56,4,10000,0",
            "2000,100,56,4,100000,0",
            "2000,100,56,4,1000000,0",
            "2000,100,56,4,10000,1",
            "2000,100,56,4,100000,1",
            "2000,100,56,4,1000000,1",
        ]
        .join(";")
    });
    for case in cases.split(';') {
        let file = std::env::temp_dir().join(format!("oxy-memcase-{}.txt", uuid::Uuid::new_v4()));
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "decision::measures::bench::memory_case_entry",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(MEMORY_CASE, case)
            .env(MEMORY_OUT, &file)
            .output()
            .unwrap();
        match std::fs::read_to_string(&file) {
            Ok(line) => println!("{line}"),
            Err(_) => println!(
                "MEMCASE {case}: no result (status {:?}): {}",
                out.status,
                String::from_utf8_lossy(&out.stderr)
                    .lines()
                    .rev()
                    .take(5)
                    .collect::<Vec<_>>()
                    .join(" | ")
            ),
        }
    }
}
