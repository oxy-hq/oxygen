//! Who may see which tenant. Every list in every endpoint goes through
//! `Scope`, so the rule is tested here once and the endpoints are tested for
//! using it in `tests.rs`.

use std::collections::HashMap;

use uuid::Uuid;

use super::super::stats::Owner;
use super::common::Scope;

pub(super) const ACME: Uuid = Uuid::from_u128(0xA);
pub(super) const POKE: Uuid = Uuid::from_u128(0xB);

pub(super) fn owners() -> HashMap<String, Owner> {
    let owner = |ws: u128, name: &str, org: Uuid, org_name: &str| Owner {
        workspace_id: Uuid::from_u128(ws),
        workspace_name: name.into(),
        org_id: Some(org),
        org_name: Some(org_name.into()),
    };
    HashMap::from([
        (
            "pokehouse".to_string(),
            owner(1, "prod", POKE, "Poke House"),
        ),
        ("oxy-ws-acme".to_string(), owner(2, "default", ACME, "Acme")),
        // Oxy has a workspace for it and Airhouse lists no such tenant.
        ("oxy-ws-new".to_string(), owner(3, "fresh", ACME, "Acme")),
    ])
}

#[test]
fn an_unbounded_caller_sees_every_tenant_including_one_oxy_has_no_row_for() {
    let owners = owners();
    let scope = Scope::new(&owners, None);
    for t in ["pokehouse", "oxy-ws-acme", "orphan"] {
        assert!(scope.visible(t), "{t}");
    }
}

#[test]
fn a_bounded_caller_sees_their_orgs_tenants_only() {
    let owners = owners();
    let orgs = [ACME];
    let scope = Scope::new(&owners, Some(&orgs));
    assert!(scope.visible("oxy-ws-acme"));
    assert!(!scope.visible("pokehouse"), "another org's tenant");
}

/// A tenant Oxy has no workspace for belongs to no org, so no bounded grant
/// reaches it. Treating "no owner" as "no restriction" would show it to all.
#[test]
fn a_tenant_with_no_workspace_is_hidden_from_a_bounded_caller() {
    let owners = owners();
    let orgs = [ACME, POKE];
    assert!(!Scope::new(&owners, Some(&orgs)).visible("orphan"));
    assert!(!Scope::new(&owners, Some(&[])).visible("oxy-ws-acme"));
}

#[test]
fn a_list_keeps_only_visible_tenants_and_names_them() {
    let owners = owners();
    let orgs = [ACME];
    let scope = Scope::new(&owners, Some(&orgs));
    let rows = vec!["pokehouse", "oxy-ws-acme", "orphan"];
    let named = scope.name_all(rows, |t| t);
    assert_eq!(named.len(), 1);
    let names = &named[0].names;
    assert_eq!(names.tenant_id, "oxy-ws-acme");
    assert_eq!(names.workspace_name.as_deref(), Some("default"));
    assert_eq!(names.org_name.as_deref(), Some("Acme"));
}

#[test]
fn a_tenant_without_a_workspace_has_null_names() {
    let owners = owners();
    let names = Scope::new(&owners, None).names("orphan");
    assert_eq!(names.tenant_id, "orphan");
    assert!(names.workspace_id.is_none() && names.org_id.is_none());
    assert!(names.workspace_name.is_none() && names.org_name.is_none());
}

#[test]
fn known_tenants_are_scoped_and_ordered() {
    let owners = owners();
    let orgs = [ACME];
    assert_eq!(
        Scope::new(&owners, Some(&orgs)).known_tenants(),
        ["oxy-ws-acme", "oxy-ws-new"]
    );
    assert_eq!(Scope::new(&owners, None).known_tenants().len(), 3);
}
