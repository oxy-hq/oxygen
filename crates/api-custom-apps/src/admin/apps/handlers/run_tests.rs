//! Run now's own unit tests: which app a publish token's run may name. Moved
//! from `handlers_tests.rs` with custom-apps split C11 prep, so they travel with
//! `run.rs`.

use super::token_names_app;
use uuid::Uuid;

fn marker(app_id: Option<Uuid>) -> oxy_authn::types::AppPublishTokenAuth {
    oxy_authn::types::AppPublishTokenAuth {
        token_id: Uuid::new_v4(),
        app_id,
        machine_identity: None,
    }
}

#[test]
fn an_app_scoped_token_names_its_own_app_and_no_other() {
    let mine = Uuid::new_v4();
    let theirs = Uuid::new_v4();
    assert!(token_names_app(&marker(Some(mine)), mine));
    // The whole point of the route being on the allow-list: publishing to
    // an app already lets a token cause anything that app can cause, and
    // that argument covers exactly the app the token may publish to.
    assert!(!token_names_app(&marker(Some(mine)), theirs));
}

#[test]
fn an_unscoped_token_is_bounded_by_the_allow_list_alone() {
    // A staff token carries no app id; nothing here narrows it, and the
    // scope middleware is what keeps it to publish + checks.
    assert!(token_names_app(&marker(None), Uuid::new_v4()));
}
