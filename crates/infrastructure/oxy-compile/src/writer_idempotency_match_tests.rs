use super::is_unique_violation_for_idempotency;
use sea_orm::DbErr;

/// Smoke check: a synthetic error message carrying the index name
/// matches. Documents the shape we expect from the driver so a
/// future upgrade that changes the Display format trips this
/// test instead of silently turning the SupersededBy
/// short-circuit into a hard 500.
#[test]
fn matches_when_index_name_in_display() {
    let synthetic = DbErr::Custom(
        "duplicate key value violates unique constraint \
             \"idx_revisions_idempotent_ready_main\""
            .into(),
    );
    assert!(is_unique_violation_for_idempotency(&synthetic));
}

#[test]
fn does_not_match_unrelated_constraints() {
    let unrelated =
        DbErr::Custom("duplicate key value violates unique constraint \"some_other_index\"".into());
    assert!(!is_unique_violation_for_idempotency(&unrelated));
}
