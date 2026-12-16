use super::*;

const KEY: [u8; 32] = [5u8; 32];

fn ids() -> (Uuid, Uuid) {
    (Uuid::from_u128(1), Uuid::from_u128(2))
}

#[test]
fn a_bound_workspace_secret_opens_only_for_its_own_project_and_name() {
    let (project, other) = ids();
    let stored = seal_workspace_secret_as(true, &KEY, project, "apps/a/TOKEN", "s3cret").unwrap();
    assert!(stored.starts_with("v2:"), "{stored}");
    assert_eq!(
        open_workspace_secret(&KEY, project, "apps/a/TOKEN", &stored).unwrap(),
        "s3cret"
    );
    // Read by another project's reader: the row a lookup bug would return.
    assert!(open_workspace_secret(&KEY, other, "apps/a/TOKEN", &stored).is_err());
    // Copied into another name of the same project: another app's path.
    assert!(open_workspace_secret(&KEY, project, "apps/b/TOKEN", &stored).is_err());
    // Without its prefix it is not an unbound value either.
    assert!(open_workspace_secret(&KEY, project, "apps/a/TOKEN", &stored[3..]).is_err());
}

#[test]
fn an_unbound_workspace_secret_still_opens_for_any_reader() {
    let (project, other) = ids();
    let stored = seal_workspace_secret_as(false, &KEY, project, "OPENAI_API_KEY", "k").unwrap();
    assert!(!stored.contains(':'), "base64 has no `:`: {stored}");
    // The framing every existing row has: base64 of the plain envelope.
    let written_before =
        general_purpose::STANDARD.encode(envelope::seal_with_key(&KEY, b"k").unwrap());
    for value in [&stored, &written_before] {
        assert_eq!(
            open_workspace_secret(&KEY, project, "OPENAI_API_KEY", value).unwrap(),
            "k"
        );
        assert_eq!(
            open_workspace_secret(&KEY, other, "ANY", value).unwrap(),
            "k"
        );
    }
}

#[test]
fn a_bound_org_secret_opens_only_as_its_own_org_and_name() {
    let (org, other) = ids();
    let (blob, version) = seal_org_secret_as(true, &KEY, org, "slack_bot_token", b"xoxb").unwrap();
    assert_eq!(version, ORG_BOUND_VERSION);
    assert_eq!(
        open_org_secret(&KEY, version, org, "slack_bot_token", &blob).unwrap(),
        b"xoxb"
    );
    assert!(open_org_secret(&KEY, version, other, "slack_bot_token", &blob).is_err());
    assert!(open_org_secret(&KEY, version, org, "unifi_api_key", &blob).is_err());
    // Relabelled as unbound, it does not open either.
    assert!(open_org_secret(&KEY, ORG_UNBOUND_VERSION, org, "slack_bot_token", &blob).is_err());
}

#[test]
fn an_unbound_org_secret_opens_and_an_unknown_version_is_refused() {
    let (org, _) = ids();
    let (blob, version) = seal_org_secret_as(false, &KEY, org, "n", b"v").unwrap();
    assert_eq!(version, ORG_UNBOUND_VERSION);
    assert_eq!(
        open_org_secret(&KEY, version, org, "n", &blob).unwrap(),
        b"v"
    );
    let err = open_org_secret(&KEY, 3, org, "n", &blob).unwrap_err();
    assert!(
        err.to_string().contains("unsupported key_version 3"),
        "{err}"
    );
}

/// The rollout's second step: new values are written bound, and the services
/// write through these.
#[test]
fn new_values_are_written_bound() {
    let (tenant, _) = ids();
    let stored = seal_workspace_secret(&KEY, tenant, "N", "v").unwrap();
    assert!(stored.starts_with(WORKSPACE_BOUND_PREFIX), "{stored}");
    assert_eq!(
        open_workspace_secret(&KEY, tenant, "N", &stored).unwrap(),
        "v"
    );
    let (blob, version) = seal_org_secret(&KEY, tenant, "n", b"v").unwrap();
    assert_eq!(version, ORG_BOUND_VERSION);
    assert_eq!(
        open_org_secret(&KEY, version, tenant, "n", &blob).unwrap(),
        b"v"
    );
}
