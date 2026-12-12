//! What this crate holds the kernel SQL-rules contract (`oxy-sql-rules`,
//! domain A1) to.
//!
//! - The contract keeps its own copy of the sandbox handle's longest length
//!   (`oxy_sql_rules::app_schema::DEV_HANDLE_MAX_LEN`), because a kernel crate
//!   may not name `oxy-shared`, where the environment model states it. This
//!   crate names both, so it holds them equal.
//! - Every old path is the contract's own item, not a copy: the broker's
//!   preview write fence (`broker::preview`) and the registry read the same
//!   namespace and rewrite the verifier checks.

#[test]
fn dev_handle_max_len_matches_the_environment_model() {
    assert_eq!(
        oxy_sql_rules::app_schema::DEV_HANDLE_MAX_LEN,
        oxy_shared::custom_app_environment::DEV_HANDLE_MAX_LEN,
        "the app-schema rule and the environment model disagree on how long a sandbox handle may be"
    );
}

/// The old paths are the contract's items: a value of one is a value of the
/// other, so the broker's fence and the contract's verifier cannot drift.
#[cfg(feature = "preview-sql")]
#[test]
fn the_old_paths_are_the_contracts_own_items() {
    fn same_namespace(
        ns: oxy_sql_rules::preview_sql::PreviewNamespace,
    ) -> crate::preview_sql::PreviewNamespace {
        ns
    }
    fn same_refusal(r: oxy_sql_rules::sql_rules::Refused) -> crate::sql_rules::Refused {
        r
    }
    let ns = same_namespace(oxy_sql_rules::preview_sql::PreviewNamespace::for_branch(
        uuid::Uuid::from_u128(7),
        "feature/x",
    ));
    assert!(ns.owns_schema(&format!("preview_{}__app_w", ns.key())));
    let _ = same_refusal;
}
