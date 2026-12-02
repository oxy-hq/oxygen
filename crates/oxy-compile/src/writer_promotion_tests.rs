use super::*;

fn input(promote: bool, status: RevisionStatus, kind: &str, schemas: u32) -> FinaliseInput<'_> {
    FinaliseInput {
        status,
        file_count_seen: 0,
        file_count_compiled: 0,
        file_count_failed: 0,
        failures: &[],
        problems: &[],
        rows: &[],
        promote,
        kind: kind.to_string(),
        schema_migration_count: schemas,
        sources: &[],
        fingerprints: &[],
    }
}

#[test]
fn plain_promote_is_immediate() {
    // The overwhelmingly common case: no `schemas/` directory, so
    // nothing to apply and no reason to defer.
    assert_eq!(
        decide_promotion(&input(true, RevisionStatus::Ready, "main", 0)),
        Promotion::Promoted
    );
}

#[test]
fn ddl_defers_and_carries_the_count() {
    assert_eq!(
        decide_promotion(&input(true, RevisionStatus::Ready, "main", 3)),
        Promotion::Deferred {
            schema_migration_count: 3
        }
    );
}

#[test]
fn a_draft_never_defers() {
    // The sharp one. A draft is scoped to one user and is never
    // promoted — but the org's OLTP database is shared by everyone.
    // Reporting `Deferred` here would invite the caller to apply one
    // person's in-progress DDL to the whole org.
    assert_eq!(
        decide_promotion(&input(true, RevisionStatus::Ready, "draft", 2)),
        Promotion::NotRequested
    );
}

#[test]
fn a_staging_revision_never_promotes_even_when_asked() {
    // A staging revision is a branch head a custom-app draft build pins.
    // `promote: true` must not move `current_revision_id` onto it, and its
    // DDL must not be applied to the org's database either.
    assert_eq!(
        decide_promotion(&input(true, RevisionStatus::Ready, "staging", 0)),
        Promotion::NotRequested
    );
    assert_eq!(
        decide_promotion(&input(true, RevisionStatus::Ready, "staging", 2)),
        Promotion::NotRequested
    );
}

#[test]
fn a_failed_compile_never_defers() {
    // Same hazard as the draft: the revision will never go live, so
    // applying its DDL would mutate the tenant database on behalf of a
    // revision nobody will ever serve.
    assert_eq!(
        decide_promotion(&input(true, RevisionStatus::Failed, "main", 2)),
        Promotion::NotRequested
    );
}

#[test]
fn observation_mode_never_defers() {
    // `oxy compile` without --promote is observation-only. It must not
    // touch the tenant database either.
    assert_eq!(
        decide_promotion(&input(false, RevisionStatus::Ready, "main", 2)),
        Promotion::NotRequested
    );
}
