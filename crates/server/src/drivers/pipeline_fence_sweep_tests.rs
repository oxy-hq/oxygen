use super::*;

fn app(slug: &str) -> (Uuid, String) {
    (Uuid::new_v4(), slug.to_string())
}

/// An app that took the slug writes its production schema and its siblings.
#[test]
fn the_app_that_took_the_slug_owns_its_schema_and_its_siblings() {
    let acme = app("acme");
    let other = app("acme-two");
    let apps = [acme.clone(), other];
    assert_eq!(owners_of("app_acme", &apps), vec![acme.0]);
    assert_eq!(owners_of("app_acme__staging", &apps), vec![acme.0]);
    assert_eq!(owners_of("app_acme__dev_tay", &apps), vec![acme.0]);
}

/// A slug that only shares a prefix writes another schema: `acme-two`'s is
/// `app_acme_two`, one underscore, never `app_acme`'s sibling.
#[test]
fn a_prefix_of_another_slug_is_not_an_owner() {
    let apps = [app("acme-two")];
    assert!(owners_of("app_acme", &apps).is_empty());
    assert!(owners_of("app_acme__staging", &apps).is_empty());
}

/// A legacy slug with `--` derives `app_a__staging`, which is also app `a`'s
/// staging sibling: both write it, so both count.
#[test]
fn a_legacy_double_hyphen_slug_and_the_app_whose_sibling_it_names_both_own_it() {
    let legacy = app("a--staging");
    let a = app("a");
    let mut owners = owners_of("app_a__staging", &[legacy.clone(), a.clone()]);
    owners.sort();
    let mut want = vec![legacy.0, a.0];
    want.sort();
    assert_eq!(owners, want);
}

/// No live app: nobody owns it.
#[test]
fn no_apps_no_owners() {
    assert!(owners_of("app_acme", &[]).is_empty());
}
