/// The schema inspector moved to `oxy-api-workspace-config` (domain S7, F8)
/// and its quoting rules to `oxy_config::sql_quoting`. This one re-export stays
/// only because `oxy-workspace-runtime`'s
/// `the_schema_inspector_writes_a_literal_by_the_same_rule` test names this
/// path; delete it when that test names `oxy_config::sql_quoting` instead.
///
/// The sync cache reader (`SemanticManager` and its storage) went to
/// `oxy_api_workspace_config::semantic_cache` in domain S7-3b(v) (F8 iii).
pub mod inspector {
    pub use oxy_config::sql_quoting::sql_string_literal;
}
