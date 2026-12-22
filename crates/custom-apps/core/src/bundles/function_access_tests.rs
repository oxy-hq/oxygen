use serde_json::{Value, json};

use super::*;

/// The rules as they apply once publish accepts the field.
fn check(spec: Value) -> Result<(), BundleValidation> {
    check_functions_when(&[("export".to_string(), spec)], true)
}

/// The release that first enforces `access` does not accept it at publish: an
/// older binary would serve the build with no gate at all. Turning
/// `PUBLISH_ACCEPTS` on is the next release's change, and this test's.
#[test]
fn publish_does_not_accept_access_in_the_release_that_first_enforces_it() {
    assert!(!PUBLISH_ACCEPTS);
    let specs = [("export".to_string(), json!({ "access": "admin" }))];
    let err = check_functions(&specs).expect_err("refused");
    assert_eq!(err.check, NOT_ACCEPTED_CHECK);
    assert!(err.message.contains("functions.export.access"), "{err}");
    // A function that states none is as it always was.
    assert!(check_functions(&[("export".to_string(), json!({ "route": true }))]).is_ok());
    assert!(check_functions(&[("export".to_string(), json!({ "access": null }))]).is_ok());
}

fn refused(spec: Value) -> BundleValidation {
    check(spec).expect_err("refused")
}

/// Every shape of caller the platform resolves an app role for, and some it
/// never does: the role is a string the model produced, so anything else is
/// "no standing" as far as the gate can tell.
const ROLES: [Option<&str>; 7] = [
    None,
    Some("admin"),
    Some("member"),
    Some(""),
    Some("Admin"),
    Some("admin "),
    Some("owner"),
];

#[test]
fn a_function_without_access_passes() {
    assert!(check(json!({ "route": true })).is_ok());
    assert!(check(json!({ "access": null })).is_ok());
    assert!(check(json!({ "access": "admin", "route": true, "schedule": "0 * * * *" })).is_ok());
}

#[test]
fn admin_is_the_only_value() {
    for value in [
        json!("owner"),
        json!("member"),
        json!("Admin"),
        json!(""),
        json!(true),
        json!(1),
        json!(["admin"]),
        json!({ "role": "admin" }),
    ] {
        let err = refused(json!({ "access": value }));
        assert_eq!(err.check, INVALID_CHECK, "{value}");
        assert!(err.message.contains("functions.export.access"), "{err}");
    }
}

/// A webhook is called by a provider, so the gate would apply to no one:
/// refused at publish, naming both fields, whatever else the entry holds.
#[test]
fn access_beside_a_webhook_is_refused() {
    let err = refused(json!({
        "access": "admin",
        "webhook": { "secretVar": "HOOK_SECRET" }
    }));
    assert_eq!(err.check, WEBHOOK_REFUSAL);
    assert!(err.message.contains("export"), "{err}");
    // An empty webhook block is still a webhook block.
    assert_eq!(
        refused(json!({ "access": "admin", "route": true, "webhook": {} })).check,
        WEBHOOK_REFUSAL
    );
    // A null one is no block, as everywhere else in the manifest.
    assert!(check(json!({ "access": "admin", "webhook": null })).is_ok());
    // A webhook with no access is as it always was.
    assert!(check(json!({ "webhook": { "secretVar": "HOOK_SECRET" } })).is_ok());
}

/// A message is sent by someone outside the app, not a person the app resolved
/// a role for, so the gate would apply to no one: refused beside `mail`.
#[test]
fn access_beside_mail_is_refused() {
    let err = refused(json!({ "access": "admin", "mail": {} }));
    assert_eq!(err.check, MAIL_REFUSAL);
    assert!(err.message.contains("export"), "{err}");
    assert!(check(json!({ "access": "admin", "mail": null })).is_ok());
    assert!(check(json!({ "mail": { "allowFrom": ["*@a.test"] } })).is_ok());
}

/// `ctx.apps.call` and a delivered send run the callee as the person behind
/// them, so a gate on the route alone would be walked around through another
/// app.
#[test]
fn access_beside_callable_is_refused() {
    let err = refused(json!({ "access": "admin", "route": true, "callable": true }));
    assert_eq!(err.check, CALLABLE_REFUSAL);
    assert!(err.message.contains("export"), "{err}");
    // Only `true` makes a function callable, as the call door reads it.
    assert!(check(json!({ "access": "admin", "callable": false })).is_ok());
    assert!(check(json!({ "access": "admin", "callable": null })).is_ok());
    // A callable function with no access is as it always was.
    assert!(check(json!({ "callable": true })).is_ok());
}

/// The backstop for a stored build that holds the pair anyway: a run made for
/// a person is refused whatever `access` says, and the system is not asked.
#[test]
fn a_person_run_of_a_gated_function_is_refused_at_the_call_and_send_doors() {
    for access in [FunctionAccess::Admin, FunctionAccess::Unrecognised] {
        assert!(access.refuses_a_person_run(true), "{access:?}");
        assert!(!access.refuses_a_person_run(false), "{access:?}");
    }
    assert!(!FunctionAccess::Anyone.refuses_a_person_run(true));
    assert!(!FunctionAccess::Anyone.refuses_a_person_run(false));
}

#[test]
fn the_first_offending_function_is_named() {
    let err = check_functions_when(
        &[
            ("fine".to_string(), json!({ "access": "admin" })),
            ("odd".to_string(), json!({ "access": "root" })),
        ],
        true,
    )
    .expect_err("refused");
    assert!(err.message.contains("functions.odd.access"), "{err}");
}

#[test]
fn the_field_is_read_from_the_stored_entry() {
    let of = |spec: Value| FunctionAccess::of_spec(Some(&spec));
    assert_eq!(FunctionAccess::of_spec(None), FunctionAccess::Anyone);
    assert_eq!(of(json!({})), FunctionAccess::Anyone);
    assert_eq!(of(json!({ "access": null })), FunctionAccess::Anyone);
    assert_eq!(of(json!({ "access": "admin" })), FunctionAccess::Admin);
    // What publish would have refused is read as closed, never as open.
    for value in [
        json!("owner"),
        json!("Admin"),
        json!(""),
        json!(true),
        json!(["admin"]),
    ] {
        assert_eq!(
            of(json!({ "access": value })),
            FunctionAccess::Unrecognised,
            "{value}"
        );
    }
    // Not the typed entry's business: an entry that fails to parse for another
    // reason still carries its gate.
    assert_eq!(
        of(json!({ "access": "admin", "timeoutSeconds": "soon" })),
        FunctionAccess::Admin
    );
}

/// The contract, over every caller shape: the platform's `ctx.user.appRole`
/// is `"admin"` exactly when the gate lets an `access: "admin"` call through,
/// and the default lets everyone through. Any other word never does.
#[test]
fn the_gate_answers_exactly_app_role_is_admin() {
    for role in ROLES {
        assert_eq!(
            FunctionAccess::Admin.admits(role),
            role == Some("admin"),
            "{role:?}"
        );
        assert!(FunctionAccess::Anyone.admits(role), "{role:?}");
        assert!(!FunctionAccess::Unrecognised.admits(role), "{role:?}");
    }
}
