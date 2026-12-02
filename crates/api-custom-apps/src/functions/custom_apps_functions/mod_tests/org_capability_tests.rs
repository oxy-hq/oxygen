use super::FunctionManifestEntry;

/// `ctx.org.people()` is DENIED unless the manifest asks for it.
///
/// Every arm here is a way an author could fail to declare the capability,
/// and all of them must land on `false`. A capability that fails OPEN is
/// not a bug in a feature, it is a directory handed to a bundle the tenant
/// did not write — so the absence cases are asserted individually rather
/// than as one "default is false".
#[test]
fn org_read_fails_closed_on_every_way_of_not_asking() {
    let deny = [
        ("no manifest block at all", r#"{}"#),
        ("an empty org block", r#"{"org":{}}"#),
        ("read explicitly false", r#"{"org":{"read":false}}"#),
        ("org present but null", r#"{"org":null}"#),
        // A neighbouring capability must not carry this one in with it.
        (
            "some OTHER capability granted",
            r#"{"storage":{"read":true},"email":{"send":true}}"#,
        ),
    ];
    for (why, json) in deny {
        let m: FunctionManifestEntry = serde_json::from_str(json)
            .unwrap_or_else(|e| panic!("{why}: manifest did not parse: {e}"));
        assert!(!m.org_read(), "org.read must be denied when there is {why}");
    }

    // And the one shape that grants it actually does, so the test above is
    // not passing because `org_read()` returns false unconditionally.
    let granted: FunctionManifestEntry = serde_json::from_str(r#"{"org":{"read":true}}"#).unwrap();
    assert!(
        granted.org_read(),
        "org.read must be granted when asked for"
    );
}

/// Declaring the directory does not quietly grant anything else.
///
/// The capabilities are independent by construction, and this pins that:
/// an app that wants to name a colleague has not thereby asked to email
/// one, write a secret, or reach the app's storage silo.
#[test]
fn asking_for_the_directory_grants_only_the_directory() {
    let m: FunctionManifestEntry = serde_json::from_str(r#"{"org":{"read":true}}"#).unwrap();
    assert!(m.org_read());
    assert!(!m.email_send(), "org.read must not imply email.send");
    assert!(!m.secrets_write(), "org.read must not imply secrets.write");
    assert!(!m.storage_read(), "org.read must not imply storage.read");
    assert!(!m.storage_write(), "org.read must not imply storage.write");
    assert!(
        !m.platform_facts(),
        "org.read must not imply platform.facts"
    );
}

/// `ctx.math` is DENIED unless the manifest asks for it, by the one shape
/// that grants it, and asking grants nothing else.
#[test]
fn decisions_fail_closed_on_every_way_of_not_asking() {
    let deny = [
        ("no manifest block at all", r#"{}"#),
        ("an empty decisions block", r#"{"decisions":{}}"#),
        (
            "enabled explicitly false",
            r#"{"decisions":{"enabled":false}}"#,
        ),
        ("decisions present but null", r#"{"decisions":null}"#),
        (
            "the airhouse store instead",
            r#"{"airhouse":{"enabled":true}}"#,
        ),
    ];
    for (why, json) in deny {
        let m: FunctionManifestEntry = serde_json::from_str(json)
            .unwrap_or_else(|e| panic!("{why}: manifest did not parse: {e}"));
        assert!(
            !m.decisions(),
            "decisions must be denied when there is {why}"
        );
    }
    let granted: FunctionManifestEntry =
        serde_json::from_str(r#"{"decisions":{"enabled":true}}"#).unwrap();
    assert!(granted.decisions());
    assert!(!granted.airhouse_enabled() && !granted.oltp_enabled());
    assert!(!granted.platform_facts() && !granted.org_read());
}

/// `ctx.platform.facts()` is DENIED unless the manifest asks for it, by
/// the one shape that grants it, and asking grants nothing else.
#[test]
fn platform_facts_fails_closed_on_every_way_of_not_asking() {
    let deny = [
        ("no manifest block at all", r#"{}"#),
        ("an empty platform block", r#"{"platform":{}}"#),
        ("facts explicitly false", r#"{"platform":{"facts":false}}"#),
        ("platform present but null", r#"{"platform":null}"#),
        ("the org directory instead", r#"{"org":{"read":true}}"#),
    ];
    for (why, json) in deny {
        let m: FunctionManifestEntry = serde_json::from_str(json)
            .unwrap_or_else(|e| panic!("{why}: manifest did not parse: {e}"));
        assert!(
            !m.platform_facts(),
            "platform.facts must be denied when there is {why}"
        );
    }
    let granted: FunctionManifestEntry =
        serde_json::from_str(r#"{"platform":{"facts":true}}"#).unwrap();
    assert!(
        granted.platform_facts(),
        "platform.facts must be granted when asked for"
    );
    assert!(
        !granted.org_read(),
        "platform.facts must not imply org.read"
    );
    assert!(
        !granted.email_send(),
        "platform.facts must not imply email.send"
    );
    assert!(
        !granted.storage_read(),
        "platform.facts must not imply storage.read"
    );
}
