use std::collections::BTreeMap;

use super::*;

const RESTOCK: [&str; 5] = [
    "warehouse -= ship",
    "in_transit.schedule(ship, after: lead_days)",
    "fba_stock += in_transit.arrive()",
    "sold = min(demand, fba_stock);  fba_stock -= sold",
    "unmet = demand - sold",
];

fn leak(xs: &[&str]) -> &'static [String] {
    Box::leak(
        xs.iter()
            .map(|s| s.to_string())
            .collect::<Vec<_>>()
            .into_boxed_slice(),
    )
}

fn restock_scope() -> BusinessLogicScope<'static> {
    let state = BTreeMap::from([
        ("warehouse".to_string(), StateType::Number),
        ("fba_stock".to_string(), StateType::Number),
        ("in_transit".to_string(), StateType::Delay),
    ]);
    BusinessLogicScope {
        state: Box::leak(Box::new(state)),
        inputs: leak(&["demand", "lead_days"]),
        outputs: leak(&["sold", "unmet"]),
        attributes: leak(&[]),
        parameters: leak(&[]),
        causal: leak(&[]),
    }
}

fn lines(xs: &[&str]) -> Vec<String> {
    xs.iter().map(|s| s.to_string()).collect()
}

fn compiled_restock() -> DeclaredBusinessLogic {
    DeclaredBusinessLogic::compile(&lines(&RESTOCK), &restock_scope()).unwrap()
}

fn col(xs: &[f64]) -> Vec<f64> {
    xs.to_vec()
}

/// One step of the restock logic over `lag.len()` rows, `ship` given per row.
fn restock_step(
    bl: &DeclaredBusinessLogic,
    t: usize,
    (state, delays): (&mut Frame, &mut DelayLines),
    ship: &[f64],
    lag: &[f64],
) -> Result<Frame, BusinessLogicError> {
    let rows = lag.len();
    let empty = Frame::new(rows);
    let mut inputs = Frame::new(rows);
    inputs.insert("demand", vec![10.0; rows]).unwrap();
    inputs.insert("lead_days", col(lag)).unwrap();
    let mut actions = Frame::new(rows);
    actions.insert("ship", col(ship)).unwrap();
    let arrivals = BTreeMap::from([(
        "in_transit".to_string(),
        delays.take_arrivals("in_transit", t),
    )]);
    let env = BusinessLogicEnv {
        actions: &actions,
        inputs: &inputs,
        attributes: &empty,
        parameters: &empty,
        causal: &empty,
    };
    bl.run(t, state, delays, &arrivals, &env)
}

fn restock_state(rows: usize) -> (Frame, DelayLines) {
    let mut state = Frame::new(rows);
    state.insert("warehouse", vec![1000.0; rows]).unwrap();
    state.insert("fba_stock", vec![40.0; rows]).unwrap();
    (state, DelayLines::new(&["in_transit".into()], rows))
}

fn run_restock(ship_at_0: f64, lag: f64, steps: usize) -> Vec<(f64, f64)> {
    let bl = compiled_restock();
    let (mut state, mut delays) = restock_state(1);
    (0..steps)
        .map(|t| {
            let ship = if t == 0 { ship_at_0 } else { 0.0 };
            let out = restock_step(&bl, t, (&mut state, &mut delays), &[ship], &[lag]).unwrap();
            (out.get("sold").unwrap()[0], out.get("unmet").unwrap()[0])
        })
        .collect()
}

#[test]
fn no_restock_sells_out_on_day_4() {
    let r = run_restock(0.0, 8.0, 12);
    assert_eq!(r[..4].iter().map(|x| x.0).sum::<f64>(), 40.0);
    assert!(r[4..].iter().all(|x| *x == (0.0, 10.0)));
}

#[test]
fn arriving_day_9_leaves_40_unmet() {
    let r = run_restock(150.0, 8.0, 12);
    assert_eq!(r[4..8].iter().map(|x| x.1).sum::<f64>(), 40.0);
    assert_eq!(r[8], (10.0, 0.0));
}

#[test]
fn arriving_day_6_leaves_10_unmet() {
    let r = run_restock(150.0, 5.0, 12);
    assert_eq!(r.iter().map(|x| x.1).sum::<f64>(), 10.0);
    assert_eq!(r[5], (10.0, 0.0));
}

fn refusals(xs: &[&str]) -> Vec<String> {
    DeclaredBusinessLogic::compile(&lines(xs), &restock_scope())
        .unwrap_err()
        .problems
}

#[test]
fn compile_refuses_what_it_cannot_run() {
    for (lines, why) in [
        (&["y += 1"][..], "`y` is not assigned"),
        (&["unmet = state.z"][..], "unknown name `z`"),
        (
            &["a = in_transit.arrive()", "b = in_transit.arrive()"][..],
            "arrive() once",
        ),
        (&["sold = 1"][..], "output `unmet` is never assigned"),
        // Scheduled (or seeded in flight) but never read: its arrivals would vanish.
        (
            &[
                "in_transit.schedule(ship, after: lead_days)",
                "sold = demand",
                "unmet = 0",
            ][..],
            "delay line `in_transit` is never read",
        ),
    ] {
        assert!(refusals(lines).iter().any(|p| p.contains(why)), "{why}");
    }
}

#[test]
fn compile_refuses_reads_before_assignment_and_unknown_lines() {
    for (lines, why) in [
        (
            &["sold = x", "x = 1", "unmet = 0"][..],
            "local `x` before it is assigned",
        ),
        (
            &["unmet = sold", "sold = 1"][..],
            "output `sold` before it is assigned",
        ),
        (
            &["nope.schedule(1, after: 2)"][..],
            "unknown delay line `nope`",
        ),
        (
            &["sold = warehouse.arrive()"][..],
            "`warehouse` is not a delay line",
        ),
        (&["in_transit = 3"][..], "delay line `in_transit`"),
        (&["demand = 3"][..], "cannot assign to input `demand`"),
        (&["sold == 1"][..], "expected `name = expr`"),
        (&["in_transit.schedule(1, 2)"][..], "after: lag"),
    ] {
        let p = refusals(lines);
        assert!(p.iter().any(|p| p.contains(why)), "{why}: {p:?}");
    }
}

#[test]
fn every_problem_is_reported() {
    // The fourth: nothing reads `in_transit`.
    let p = refusals(&["y += 1", "unmet = state.z", "sold = nope.arrive()"]);
    assert_eq!(p.len(), 4, "{p:?}");
}

#[test]
fn ship_resolves_to_an_action_field() {
    assert!(compiled_restock().action_fields().contains("ship"));
}

#[test]
fn a_bad_lag_names_the_statement_and_row() {
    let bl = compiled_restock();
    for (lag, why) in [(0.4, "at least 1"), (f64::NAN, "lag"), (-3.0, "at least 1")] {
        let (mut state, mut delays) = restock_state(2);
        let e =
            restock_step(&bl, 0, (&mut state, &mut delays), &[1.0, 1.0], &[2.0, lag]).unwrap_err();
        assert_eq!(e.row, 1);
        assert!(e.statement.contains("schedule"), "{e}");
        assert!(e.why.contains(why), "{e}");
    }
}

#[test]
fn a_non_finite_quantity_is_refused() {
    let bl = compiled_restock();
    let (mut state, mut delays) = restock_state(1);
    let e = restock_step(&bl, 0, (&mut state, &mut delays), &[f64::INFINITY], &[2.0]).unwrap_err();
    assert_eq!(e.row, 0);
    assert!(e.why.contains("quantity"), "{e}");
}

#[test]
fn half_a_step_rounds_away_from_zero() {
    let bl = compiled_restock();
    let (mut state, mut delays) = restock_state(1);
    restock_step(&bl, 0, (&mut state, &mut delays), &[5.0], &[1.5]).unwrap();
    assert_eq!(delays.take_arrivals("in_transit", 1), [0.0]);
    assert_eq!(delays.take_arrivals("in_transit", 2), [5.0]);
}

#[test]
fn rows_run_independently() {
    let bl = compiled_restock();
    let (mut state, mut delays) = restock_state(2);
    let out = restock_step(&bl, 0, (&mut state, &mut delays), &[0.0, 7.0], &[3.0, 3.0]).unwrap();
    assert_eq!(out.get("sold").unwrap(), [10.0, 10.0]);
    assert_eq!(state.get("warehouse").unwrap(), [1000.0, 993.0]);
    assert_eq!(state.get("fba_stock").unwrap(), [30.0, 30.0]);
    assert_eq!(delays.pending("in_transit"), [0.0, 7.0]);
}
