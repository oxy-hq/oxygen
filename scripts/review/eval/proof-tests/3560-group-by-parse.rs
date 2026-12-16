// Proof test for golden case 3560-group-by-parse, finding 1 (config.rs:450: validate_group_by
// runs inside parse_reconcile_config, so one bad group_by fails the whole file).
//
// apply:     append, to crates/app/src/server/api/admin/workspace_health/reconcile/config.rs
// check:     rust_unit { crate: "oxy-app", filter: "test(one_bad_group_by_does_not_fail_the_whole_file)" }
// predicted: one bad group_by must not fail the whole file
// Only the first of the case's three expected findings is shown here, so golden.json marks that
// finding, not the case: the other two (an older binary typing group_by as a string, a group_by
// key naming the time dimension) have no small unit test and do not count as proof-eligible.
//
// Verified on Crabbox box luong-golden, 2026-12-16 (CARGO_PROFILE_DEV_DEBUG=0,
// cargo nextest run -p oxy-app --lib -E 'test(one_bad_group_by_does_not_fail_the_whole_file)'):
//   head e612cee14cf46cf9f5a826dd3a389c29584a0cc3: FAIL, exit 100, panicked with
//     "one bad group_by must not fail the whole file: Err(Error("check 'bad': group_by needs a
//     semantic or sql operand to supply the groups; both operands are constants", ...))"
//   base d9c7a20ece382c0d0f62fc79b337f0cfe7f5472e: PASS, "1 test run: 1 passed, 3085 skipped", exit 0
// So the judge calls it reproduced (head fails with the predicted text, base does not fail).

#[cfg(test)]
mod proof_group_by_isolation {
    use super::*;

    #[test]
    fn one_bad_group_by_does_not_fail_the_whole_file() {
        // `good` is valid. `bad` groups two constants, which validate_group_by refuses
        // ("both operands are constants"); a file with one bad check should still parse, so
        // the other checks (and the Reconciliation dimension) survive.
        let yaml = r#"
checks:
  - name: good
    window: { last: 1, grain: day, offset: 1 }
    tolerance: { abs: 1.0, pct: 0.5 }
    actual: { constant: 1 }
    expected: { constant: 1 }
  - name: bad
    window: { last: 1, grain: day, offset: 1 }
    tolerance: { abs: 1.0, pct: 0.5 }
    group_by: sales.restaurant_id
    actual: { constant: 1 }
    expected: { constant: 1 }
"#;
        let v: serde_json::Value = serde_yaml::from_str(yaml).unwrap();
        let parsed = parse_reconcile_config(&v);
        assert!(
            parsed.is_ok(),
            "one bad group_by must not fail the whole file: {parsed:?}"
        );
        assert_eq!(parsed.unwrap().checks.len(), 2);
    }
}
