use super::*;

fn eval1(src: &str, vars: &[(&str, f64)]) -> f64 {
    let e = parse(src).unwrap();
    let mut resolve = |p: &Path| vars.iter().position(|(n, _)| *n == p.name);
    let c = compile(&e, CallSet::Arith, &mut resolve).unwrap();
    let cols: Vec<Vec<f64>> = vars.iter().map(|(_, v)| vec![*v]).collect();
    let refs: Vec<&[f64]> = cols.iter().map(|c| c.as_slice()).collect();
    c.eval_columns(&refs, 1)[0]
}

#[test]
fn precedence_and_unary() {
    assert_eq!(eval1("2 + 3 * -4", &[]), -10.0);
    assert_eq!(eval1("(2 + 3) * 4", &[]), 20.0);
}

#[test]
fn min_max_abs_if() {
    assert_eq!(
        eval1("min(demand, stock)", &[("demand", 12.0), ("stock", 2.0)]),
        2.0
    );
    assert_eq!(eval1("max(1, 5, 3)", &[]), 5.0);
    assert_eq!(eval1("abs(-2)", &[]), 2.0);
    assert_eq!(eval1("if(unmet > 0, 1, 0)", &[("unmet", 8.0)]), 1.0);
}

#[test]
fn comparisons_are_zero_or_one() {
    assert_eq!(eval1("3 <= 2", &[]), 0.0);
    assert_eq!(eval1("3 != 2", &[]), 1.0);
}

#[test]
fn dotted_refs_parse_into_scope_and_name() {
    assert_eq!(
        parse("action.ship").unwrap(),
        Expr::Ref(Path {
            scope: Some("action".into()),
            name: "ship".into()
        })
    );
}

#[test]
fn dotted_calls_keep_their_full_name() {
    assert_eq!(
        parse("in_transit.arrive()").unwrap(),
        Expr::Call("in_transit.arrive".into(), vec![])
    );
}

#[test]
fn columns_evaluate_row_by_row() {
    let e = parse("a * b").unwrap();
    let mut resolve = |p: &Path| match p.name.as_str() {
        "a" => Some(0),
        "b" => Some(1),
        _ => None,
    };
    let c = compile(&e, CallSet::Arith, &mut resolve).unwrap();
    let (a, b) = ([1.0, 2.0, 3.0], [4.0, 5.0, 6.0]);
    assert_eq!(c.eval_columns(&[&a, &b], 3), vec![4.0, 10.0, 18.0]);
    assert_eq!(c.slots(), &[0, 1]);
}

#[test]
fn refusals_name_the_problem() {
    for (src, why) in [
        ("min(1)", "min takes at least 2"),
        ("foo(1)", "unknown function `foo`"),
        ("1 < 2 < 3", "comparison"),
        ("a +", "expected"),
        ("x", "unknown name `x`"),
    ] {
        let e = parse(src)
            .and_then(|e| compile(&e, CallSet::Arith, &mut |_| None))
            .unwrap_err();
        assert!(e.why.contains(why), "{src}: {}", e.why);
        assert!(e.to_string().contains(src), "{}", e);
    }
}

#[test]
fn goal_calls_only_in_goal_set() {
    let e = parse("p50(revenue) - p50(storage_cost)").unwrap();
    assert!(compile(&e, CallSet::Arith, &mut |_| Some(0)).is_err());
    assert!(compile(&e, CallSet::Goal, &mut |_| Some(0)).is_ok());
    assert!(
        compile(&parse("p100(revenue)").unwrap(), CallSet::Goal, &mut |_| {
            Some(0)
        })
        .is_err()
    );
    assert!(
        compile(
            &parse("p0(revenue)").unwrap(),
            CallSet::Goal,
            &mut |_| Some(0)
        )
        .is_err()
    );
}

#[test]
fn goal_compile_records_call_and_metric_per_slot() {
    let e = parse("p95(stockout_days) <= 2 + mean(revenue)").unwrap();
    let mut next = 0;
    let c = compile(&e, CallSet::Goal, &mut |_| {
        next += 1;
        Some(next - 1)
    })
    .unwrap();
    assert_eq!(c.slots(), &[0, 1]);
    let calls = c.goal_calls();
    assert_eq!(
        (calls[0].call.as_str(), calls[0].metric.as_str()),
        ("p95", "stockout_days")
    );
    assert_eq!(
        (calls[1].call.as_str(), calls[1].metric.as_str()),
        ("mean", "revenue")
    );
    assert_eq!(c.eval_columns(&[&[1.0], &[5.0]], 1), vec![1.0]);
}

#[test]
fn goal_refuses_bare_names() {
    let e = parse("revenue").unwrap();
    assert!(compile(&e, CallSet::Goal, &mut |_| Some(0)).is_err());
}

#[test]
fn division_by_zero_is_infinite_not_a_panic() {
    assert!(eval1("1 / 0", &[]).is_infinite());
}

#[test]
fn deep_nesting_is_refused_not_a_crash() {
    for src in ["(".repeat(10_000), "-".repeat(10_000)] {
        let e = parse(&src).unwrap_err();
        assert!(e.why.contains("expression nested too deeply"), "{}", e.why);
    }
    assert!(parse(&format!("{}1{}", "(".repeat(20), ")".repeat(20))).is_ok());
}

#[test]
fn nan_is_not_swallowed_by_min_max_if() {
    assert!(eval1("min(0 / 0, 1)", &[]).is_nan());
    assert!(eval1("min(1, 0 / 0)", &[]).is_nan());
    assert!(eval1("max(0 / 0, 1)", &[]).is_nan());
    assert!(eval1("max(1, 2, 0 / 0)", &[]).is_nan());
    assert!(eval1("if(0 / 0, 1, 2)", &[]).is_nan());
}

fn chain(op: &str, n: usize) -> String {
    vec!["1"; n].join(op)
}

#[test]
fn long_operator_chains_are_refused_not_crashed() {
    for op in ["+", "*", "-", "/"] {
        let err = parse(&chain(op, 100_000)).unwrap_err();
        assert!(err.why.contains("nested too deeply"), "{op}: {}", err.why);
    }
}

#[test]
fn a_flat_sum_of_200_terms_still_evaluates() {
    assert_eq!(eval1(&chain(" + ", 200), &[]), 200.0);
    assert!(parse(&chain("+", 300)).is_ok());
}

#[test]
fn comparisons_propagate_nan() {
    let zero = [("x", 0.0), ("y", 0.0)];
    assert!(eval1("if(x / y < 3, 1, 2)", &zero).is_nan());
    assert!(eval1("x / y > 0.5", &zero).is_nan());
    for op in ["<", "<=", ">", ">=", "==", "!="] {
        assert!(eval1(&format!("x / y {op} 1"), &zero).is_nan(), "{op}");
        assert!(eval1(&format!("1 {op} x / y"), &zero).is_nan(), "{op}");
    }
}

#[test]
fn a_compile_error_does_not_print_a_bogus_offset() {
    let e = compile(&parse("x + 1").unwrap(), CallSet::Arith, &mut |_| None).unwrap_err();
    assert_eq!(e.at, AT_UNKNOWN);
    assert!(!e.to_string().contains("at byte"), "{e}");
    let e = parse("a +").unwrap_err();
    assert!(e.to_string().contains("(at byte 3)"), "{e}");
}
