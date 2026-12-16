use super::*;

#[test]
fn loopback_hosts_do_not_warn_and_others_do() {
    // Loopback in every spelling — no warning.
    for hp in [
        "localhost:15432",
        "127.0.0.1:5432",
        "[::1]:5432",
        "localhost",
    ] {
        assert_eq!(non_loopback_host(hp), None, "{hp} is loopback");
    }
    // Non-loopback, including a bracketed IPv6 authority whose own colons
    // must not be mistaken for the port separator.
    assert_eq!(non_loopback_host("db.internal:5432"), Some("db.internal"));
    assert_eq!(non_loopback_host("10.0.0.5:5432"), Some("10.0.0.5"));
    assert_eq!(
        non_loopback_host("[2001:db8::1]:5432"),
        Some("[2001:db8::1]"),
        "the bracket-preserving split is the point"
    );
}

/// Adoption is scoped to names Oxy derives, and nothing else.
///
/// The whole safety argument is that `oxy-org-<uuid>` identifies one org,
/// so a match cannot be a coincidence. A chosen name must keep the
/// collision guard — that is what the `airhouse` incident was about, where
/// adopting would have crossed two tenants.
#[test]
fn only_a_derived_project_name_is_adoptable() {
    let org = Uuid::new_v4();
    assert!(is_derived_project_name(&project_name_for(org)));

    for chosen in [
        "oxy-org-not-a-uuid",
        "oxy-org-",
        "bookings",
        "oxy-org-00000000-0000-0000-0000-00000000000",
        "prefix-oxy-org-11111111-2222-3333-4444-555555555555",
        // FORMAT, not merely shape. `Uuid::parse_str` accepts all three of
        // these; `project_name_for` renders none of them, and on Neon this
        // predicate is the only thing between a chosen name and an adoption
        // that resets someone's owner password.
        "oxy-org-{11111111-2222-3333-4444-555555555555}",
        "oxy-org-11111111222233334444555555555555",
        "oxy-org-urn:uuid:11111111-2222-3333-4444-555555555555",
        "oxy-org-11111111-2222-3333-4444-555555555555-suffix",
    ] {
        assert!(
            !is_derived_project_name(chosen),
            "{chosen} must keep the collision guard"
        );
    }
}

/// The destructive branch must fire on the CHECK failing and on nothing
/// else. Every case below is a real failure of the very statement that
/// carries `ERRCODE = 'OXY01'` in its text, which is why matching the
/// rendered error could not tell them apart.
#[test]
fn only_the_confinement_check_itself_counts_as_unconfined() {
    let confined_check = crate::roles::assert_confined_sql("app_x_rw").unwrap();
    let raised = SqlError::Statement {
        statement: confined_check.clone(),
        source_message: "[OXY01] role \"app_x_rw\" is not confined: CREATEDB".to_string(),
    };
    assert!(is_unconfined(&raised));

    for source_message in [
        // A statement timeout on that statement.
        "[57014] canceling statement due to statement timeout",
        // The connection dying mid-batch.
        "connection closed",
        // A Neon compute waking up.
        "[57P03] the database system is starting up",
    ] {
        let e = SqlError::Statement {
            statement: confined_check.clone(),
            source_message: source_message.to_string(),
        };
        assert!(
            !is_unconfined(&e),
            "`{source_message}` classified as unconfined — it would delete a working role"
        );
    }

    assert!(!is_unconfined(&SqlError::Connect(
        "[OXY01] whatever".into()
    )));
}

#[test]
fn project_name_is_deterministic_and_derivable_from_the_org() {
    let org = Uuid::parse_str("11111111-2222-3333-4444-555555555555").unwrap();
    assert_eq!(
        project_name_for(org),
        "oxy-org-11111111-2222-3333-4444-555555555555"
    );
    assert_eq!(project_name_for(org), project_name_for(org));
}

#[test]
fn only_the_local_provider_disables_tls() {
    assert_eq!(sslmode_for("local"), "disable");
    // Anything managed, and anything unrecognised, must require TLS —
    // failing closed matters more here than a working connection.
    for p in ["neon", "mock", "", "LOCAL", "somethingnew"] {
        assert_eq!(sslmode_for(p), "require", "provider {p:?} must require TLS");
    }
}

#[test]
fn only_the_local_provider_skips_cert_verification() {
    // `require` encrypts but does not authenticate the peer, so the analyst
    // connector upgrades a verifying provider to `verify-full`. Exactly the
    // providers that require TLS must also verify it — a managed tenant on a
    // public cert cannot be handed to an unauthenticated server.
    assert!(!verify_tls_for("local"), "loopback has no cert to verify");
    for p in ["neon", "mock", "", "LOCAL", "somethingnew"] {
        assert!(
            verify_tls_for(p),
            "provider {p:?} requires TLS, so it must also verify the cert"
        );
    }
}

/// A provider switch must be refused, not reconciled.
///
/// Found by pointing a control plane that already held a `local` tenant at
/// real Neon: the recorded `project_id` was a database name with
/// underscores, which Neon rejected on format. That error was luck. Had the
/// id parsed, Neon would have answered 404, `get_project` would return
/// `Ok(None)`, and reconcile would have created a SECOND database while the
/// row still pointed at the first.
/// `is_unconfined` gates a DESTRUCTIVE branch — it deletes the role through
/// the provider — so it must fire only on the confinement check's own
/// signal.
///
/// It used to match the substring "is not confined", which appears in
/// `assert_confined_sql`'s SQL **text**; `SqlError::Statement` embeds the
/// failing statement, so a dropped connection or a timeout on that
/// statement classified as unconfined and dropped the role.
#[test]
fn only_the_confinement_check_triggers_the_destructive_branch() {
    let real = SqlError::Statement {
        statement: "DO $$ ... $$".to_string(),
        source_message: "[OXY01] role app_x_rw is not confined: createdb".to_string(),
    };
    assert!(is_unconfined(&real));

    // The statement text alone must not be enough — this is the shape that
    // used to match: the SQL echoed back after an unrelated failure.
    let timeout = SqlError::Statement {
        statement: "DO $$ ... RAISE EXCEPTION 'role % is not confined: %' ... $$".to_string(),
        source_message: "[57014] canceling statement due to statement timeout".to_string(),
    };
    assert!(
        !is_unconfined(&timeout),
        "a timeout must not delete the role"
    );

    let dropped = SqlError::Connect("connection closed".to_string());
    assert!(
        !is_unconfined(&dropped),
        "a dropped connection must not either"
    );
}

#[test]
fn a_provider_mismatch_names_both_sides_and_refuses() {
    let err = ProvisionerError::ProviderMismatch {
        org_id: Uuid::from_u128(7),
        recorded: "local".to_string(),
        configured: "neon",
    };
    let msg = err.to_string();
    // Both providers must appear: an operator's next move depends on which
    // direction they were switching.
    assert!(
        msg.contains("local"),
        "must name the recorded provider: {msg}"
    );
    assert!(
        msg.contains("neon"),
        "must name the configured provider: {msg}"
    );
    assert!(
        msg.contains("deprovision"),
        "must say how to proceed, not just that it refused: {msg}"
    );
}

#[test]
fn a_namespace_conflict_names_both_workspaces_and_the_fix() {
    let owner = Uuid::from_u128(1);
    let claimant = Uuid::from_u128(2);
    let err = ProvisionerError::SchemaNamespaceClaimed {
        org_id: Uuid::from_u128(9),
        schema: "app_bookings".into(),
        owner,
        claimant,
    };
    let msg = err.to_string();
    // An operator hitting this needs to know who holds it and what to do —
    // "conflict" alone sends them digging through two repos.
    assert!(msg.contains("app_bookings"), "got {msg}");
    assert!(msg.contains(&owner.to_string()), "got {msg}");
    assert!(msg.contains(&claimant.to_string()), "got {msg}");
    assert!(msg.contains("Rename the writer"), "got {msg}");
}

#[test]
fn writer_credentials_debug_redacts_the_password() {
    let creds = WriterCredentials {
        schema_name: "app_bookings".into(),
        role_name: "app_bookings_rw".into(),
        dsn: "postgres://app_bookings_rw:sup3rs3cret@host/db".into(),
    };
    let rendered = format!("{creds:?}");
    assert!(!rendered.contains("sup3rs3cret"), "got {rendered}");
    assert!(rendered.contains("app_bookings_rw"), "got {rendered}");
}

#[test]
fn provider_errors_that_are_not_retryable_stay_that_way_through_conversion() {
    let err: ProvisionerError = ProviderError::ProjectNameTaken("oxy-org-x".into()).into();
    assert!(matches!(
        err,
        ProvisionerError::Provider(ProviderError::ProjectNameTaken(_))
    ));
}
