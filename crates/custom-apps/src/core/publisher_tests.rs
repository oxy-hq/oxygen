use super::*;

fn applied(files: &[&str]) -> Applied {
    Applied {
        applied: files.iter().map(|f| f.to_string()).collect(),
        ..Applied::default()
    }
}

/// A success that applied nothing is the one result that stays quiet.
#[test]
fn an_apply_that_applied_nothing_does_not_announce() {
    let nothing = PromotedApplied {
        oltp: Applied {
            already_applied: 3,
            ..Applied::default()
        },
        airhouse: applied(&[]),
    };
    assert!(!announces_migration(&Ok(nothing)));
}

/// One applied file in either store announces.
#[test]
fn an_apply_of_any_file_announces() {
    for done in [
        PromotedApplied {
            oltp: applied(&["0001_a.sql"]),
            airhouse: applied(&[]),
        },
        PromotedApplied {
            oltp: applied(&[]),
            airhouse: applied(&["0001_a.sql"]),
        },
    ] {
        assert!(announces_migration(&Ok(done)));
    }
}

/// A failure announces whatever it says: it may follow files that applied.
#[test]
fn a_failed_apply_announces() {
    assert!(announces_migration(&Err(MigrationError::Busy)));
}
