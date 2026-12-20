use super::*;

fn claim(seconds: i64, name: &str) -> OrgClaim {
    OrgClaim {
        created: Some(1_700_000_000 + seconds),
        name: name.to_string(),
    }
}

#[test]
fn the_oldest_claims_up_to_the_cap_are_kept() {
    let claims = vec![claim(30, "c"), claim(10, "a"), claim(20, "b")];

    assert!(!over_cap(claims.clone(), "a", 2));
    assert!(!over_cap(claims.clone(), "b", 2));
    assert!(over_cap(claims, "c", 2));
}

#[test]
fn a_tie_in_time_is_broken_by_name_so_racing_workers_agree() {
    let claims = vec![claim(10, "y"), claim(10, "x")];

    assert!(!over_cap(claims.clone(), "x", 1));
    assert!(over_cap(claims, "y", 1));
}

#[test]
fn a_claim_the_list_missed_ranks_last() {
    let claims = vec![claim(10, "a")];

    assert!(!over_cap(claims.clone(), "missing", 2));
    assert!(over_cap(claims, "missing", 1));
}

#[test]
fn a_claim_with_no_creation_time_ranks_after_the_timed_ones() {
    let untimed = OrgClaim {
        created: None,
        name: "a".to_string(),
    };
    let claims = vec![untimed, claim(10, "z")];

    assert!(!over_cap(claims.clone(), "z", 1));
    assert!(over_cap(claims, "a", 1));
}

#[test]
fn only_a_tenant_owner_counts_against_an_org() {
    let org = Uuid::from_u128(7);
    let workspace = Uuid::from_u128(8);

    assert_eq!(org_of(&Owner::Org(org)), Some(org));
    assert_eq!(org_of(&Owner::Workspace { org, workspace }), Some(org));
    assert_eq!(org_of(&Owner::Platform), None);
}

#[test]
fn past_the_cap_is_a_wait() {
    assert!(refusal(3).retryable());
}
