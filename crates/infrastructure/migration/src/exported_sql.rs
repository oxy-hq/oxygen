//! The statements and predicates of single migrations that code outside this
//! crate names: a backfill a test replays, an index predicate a query must
//! repeat. `lib.rs` re-exports all of it, so every path stays
//! `migration::<NAME>`.
//!
//! They sit here because `lib.rs` is the registry, two lines a migration, and
//! is at the file-size limit: a constant exported from a new migration goes
//! here, not there.

pub use super::m20260922_000001_app_environments::BACKFILL_SQL as APP_ENVIRONMENTS_BACKFILL_SQL;
pub use super::m20261001_000001_api_tokens::BACKFILL_SQL as API_TOKENS_BACKFILL_SQL;
pub use super::m20261006_000003_workspace_health_transitions::BACKFILL_SQL as WORKSPACE_HEALTH_TRANSITIONS_BACKFILL_SQL;
pub use super::m20261017_000001_notification_settings::BACKFILL_SQL as NOTIFICATION_SETTINGS_BACKFILL_SQL;
pub use super::m20261017_000003_app_environment_events_retained_builds::BACKFILL_SQL as RETAINED_BUILDS_STAGING_BACKFILL_SQL;
pub use super::m20261019_000001_function_invocation_activity_index::ACTIVITY_PREDICATE as FUNCTION_INVOCATION_ACTIVITY_PREDICATE;
pub use super::m20261020_000001_drop_app_build_pointer_columns::BACKFILL_SQL as DROP_POINTER_COLUMNS_BACKFILL_SQL;
pub use super::m20261020_000001_drop_app_build_pointer_columns::RESTORE_SQL as DROP_POINTER_COLUMNS_RESTORE_SQL;
pub use super::m20261030_000001_function_invocation_failure_feed_index::FAILURE_PREDICATE as FUNCTION_INVOCATION_FAILURE_PREDICATE;
pub use super::m20261220_000100_org_team_members_orphan_cleanup::BACKFILL_SQL as ORG_TEAM_ORPHAN_CLEANUP_SQL;
pub use super::m20261220_000200_access_changed_notify::CHANNEL as ACCESS_CHANGED_CHANNEL;
pub use super::m20261220_000200_access_changed_notify::TABLES as ACCESS_CHANGED_TABLES;
