use oxy_airdynamic::checks::{
    AsOf, decision_mutations, is_backfill, leak_issues, settlement_issues,
};
use oxy_airdynamic::error::{IssueCode, KernelError, RowIssue};
use oxy_airdynamic_wire::codes::CensorKind;

fn asof(recorded: i64, issued: i64) -> AsOf {
    AsOf {
        recorded_at_us: recorded,
        issued_at_us: issued,
        target_start_utc_us: 100,
        grace_us: 10,
    }
}

#[test]
fn backfill_boundaries() {
    // recorded == target_start and within grace: not a backfill.
    assert!(!is_backfill(&asof(100, 95)));
    // recorded after target_start.
    assert!(is_backfill(&asof(101, 101)));
    // lag exactly grace: not; one past: yes.
    assert!(!is_backfill(&asof(50, 40)));
    assert!(is_backfill(&asof(51, 40)));
}

#[test]
fn leak_known_values() {
    let got = leak_issues(&[5, 10, 11, 3], &[10, 10, 10, 1]).unwrap();
    assert_eq!(
        got,
        vec![
            RowIssue {
                row: 2,
                code: IssueCode::Leak
            },
            RowIssue {
                row: 3,
                code: IssueCode::Leak
            },
        ]
    );
    assert!(matches!(
        leak_issues(&[1], &[1, 2]),
        Err(KernelError::Shape { .. })
    ));
}

#[test]
fn settlement_known_values() {
    use CensorKind::{Exact, Unsettled};
    let got = settlement_issues(&[9, 10, 11, 12], &[Exact, Exact, Exact, Unsettled], 10).unwrap();
    assert_eq!(
        got,
        vec![RowIssue {
            row: 2,
            code: IssueCode::AfterSettled
        }]
    );
    assert!(matches!(
        settlement_issues(&[1, 2], &[Exact], 0),
        Err(KernelError::Shape { .. })
    ));
}

#[test]
fn decision_mutations_known_values() {
    // key 0: 1.0, 1.0, 2.0 -> mutated on all three; key 1: 5.0, 5.0 -> not.
    let m = decision_mutations(
        &[0, 0, 0, 1, 1],
        &[1, 2, 3, 1, 1],
        &[1.0, 1.0, 2.0, 5.0, 5.0],
    )
    .unwrap();
    assert_eq!(m.first_seen, vec![true, false, false, true, false]);
    assert_eq!(m.mutated, vec![true, true, true, false, false]);
}

#[test]
fn unsorted_decisions_are_refused() {
    let err = decision_mutations(&[0, 0], &[5, 4], &[1.0, 1.0]).unwrap_err();
    assert!(matches!(err, KernelError::InvalidRow { row: 1, .. }));
    // A key may not reappear after another key.
    let err = decision_mutations(&[0, 1, 0], &[1, 1, 2], &[1.0, 1.0, 1.0]).unwrap_err();
    assert!(matches!(err, KernelError::InvalidRow { row: 2, .. }));
    // NaN taken.
    let err = decision_mutations(&[0], &[1], &[f64::NAN]).unwrap_err();
    assert!(matches!(err, KernelError::InvalidRow { row: 0, .. }));
    assert!(matches!(
        decision_mutations(&[0], &[1, 2], &[1.0]),
        Err(KernelError::Shape { .. })
    ));
}

#[test]
fn empty_inputs_are_ok() {
    assert!(leak_issues(&[], &[]).unwrap().is_empty());
    assert!(settlement_issues(&[], &[], 0).unwrap().is_empty());
    let m = decision_mutations(&[], &[], &[]).unwrap();
    assert!(m.first_seen.is_empty() && m.mutated.is_empty());
}
