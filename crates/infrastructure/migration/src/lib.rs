// bca: suppress-file(loc) -- a flat registration list: one `mod` and one `Box::new` line per
// migration, in the order they run. It grows by two lines a migration and has no logic to split.
pub use sea_orm_migration::prelude::*;

mod m20220101_000001_create_table;
mod m20241111_110133_add_agent_to_conversation;
mod m20241112_035850_add_message;
mod m20250307_090813_add_threads;
mod m20250318_230139_add_thread_references;
mod m20250501_215840_add_tasks;
mod m20250519_011103_add_workflow_to_threads;
mod m20250522_011451_drop_messages_and_conversations;
mod m20250523_123859_add_users_table;
mod m20250523_123900_add_user_id_to_threads;
mod m20250527_005652_create_table_messages;
mod m20250609_000001_create_api_keys_table;
#[allow(non_snake_case)]
mod m20250609_015141_Add_artifacts;
mod m20250611_015638_add_tokens_to_messages;
mod m20250613_090405_add_auth_fields_to_users;
mod m20250618_102934_create_github_config_table;
mod m20250624_100000_add_role_to_users;
mod m20250625_000001_add_status_to_users;
mod m20250625_151048_add_is_processing_to_thread;
mod m20250626_000001_create_secrets_table;
mod m20250708_021201_create_logs_table;
mod m20250727_150336_add_run_model;
mod m20250811_084647_add_organizations_table;
mod m20250811_084822_add_organization_users_table;
mod m20250811_085101_projects_table;
mod m20250811_090444_branches_table;
mod m20250813_071440_add_project_id_to_threads_table;
mod m20250813_071500_add_project_id_to_secrets_table;
mod m20250813_071600_add_project_id_to_runs_table;
mod m20250819_020551_add_project_id_to_api_keys_table;
mod m20250819_084109_fix_root_replay_ref_type;
mod m20250902_073902_add_active_branch_id_to_projects_table;
mod m20250902_080016_add_branch_id_to_runs_table;
mod m20250902_080217_add_project_branch_id_to_run_index_runs_table;
mod m20250923_064746_change_organization_to_workspace;
mod m20250924_015621_create_project_repos_and_update_projects;
mod m20250929_081920_create_git_namespaces_table;
mod m20251009_020233_add_run_variables_and_output;
mod m20251104_015138_add_blocks_to_message;
mod m20251204_000001_create_a2a_tasks_table;
mod m20251204_000002_create_a2a_messages_table;
mod m20251204_000003_create_a2a_task_status_table;
mod m20251204_000004_create_a2a_artifacts_table;
mod m20251219_000001_add_user_id_to_runs;
mod m20260108_000001_drop_fk_runs_project_id;
mod m20260109_000001_add_sandbox_fields_to_threads;
mod m20260302_000001_add_magic_link_to_users;
mod m20260302_000002_drop_email_verification_token;
mod m20260302_000003_drop_password_hash;
mod m20260304_000001_create_testing_tables;
mod m20260312_000001_create_run_sequences_table;
mod m20260317_000001_create_agentic_tables;
mod m20260317_000002_rename_legacy_agentic_tables;
mod m20260318_000001_add_thread_id_to_agentic_runs;
mod m20260324_000001_add_updated_by_to_secrets;
mod m20260328_000001_drop_workspace_tables;
mod m20260329_000001_add_path_to_projects;
mod m20260330_000001_add_created_by_to_projects;
mod m20260401_000001_add_owner_role;
mod m20260401_000001_add_spec_hint_to_agentic_runs;
mod m20260402_000001_add_thinking_mode_to_agentic_runs;
mod m20260402_000001_rename_projects_to_workspaces;
mod m20260408_000001_create_organizations;
mod m20260408_000002_create_org_members;
mod m20260408_000003_create_org_invitations;
mod m20260408_000004_create_workspace_members;
mod m20260408_000005_add_org_id_to_tables;
mod m20260409_000001_add_github_token_to_users;
mod m20260414_000001_drop_github_token_from_users;
mod m20260415_000001_create_github_accounts;
mod m20260415_000002_null_installation_namespace_tokens;
mod m20260416_000001_add_status_and_error_to_workspaces;
mod m20260416_000001_create_observability_tables;
mod m20260416_000002_swap_workspace_repo_for_git_namespace;
mod m20260416_000003_drop_branches_and_workspace_repos;
mod m20260424_000001_create_org_billing;
mod m20260424_000002_create_stripe_webhook_events;
mod m20260430_000001_create_feature_flags;
mod m20260525_000001_create_metric_anomalies;
mod m20260526_000001_metric_anomalies_explain_cache;
mod m20260528_000001_create_customer_apps_schema;
mod m20260528_000002_apps_add_repo_path;
mod m20260528_000003_create_app_builds;
mod m20260528_000004_app_builds_add_published_by;
mod m20260528_000005_apps_add_last_promoted;
mod m20260604_000001_metric_anomalies_filters;
mod m20260612_000001_create_app_functions;
// Legacy single-tenant Slack tables. The original CREATE migrations were
// deleted when the universal multi-tenant Slack bot replaced them, but
// dev/prod databases that had already applied them required the files
// to remain on disk for SeaORM's startup integrity check (every row in
// `seaql_migrations` must have a corresponding file). Restored verbatim
// from commit ca9def9d7 — the drop migration below removes the tables.
mod m20251114_000002_create_slack_channel_bindings_table;
mod m20251114_000003_create_slack_user_identities_table;
mod m20251114_000004_create_slack_conversation_contexts_table;
mod m20260421_000001_drop_legacy_slack_tables;
mod m20260421_000002_create_org_secrets;
mod m20260421_000003_create_slack_installations;
mod m20260421_000004_create_slack_user_links;
mod m20260421_000005_create_slack_user_preferences;
mod m20260421_000006_create_slack_threads;
mod m20260421_000007_create_slack_oauth_states;
mod m20260422_000001_create_slack_seen_events;
mod m20260424_000001_create_slack_channel_defaults;
mod m20260427_000001_slack_oauth_state_add_channel;
mod m20260529_000001_add_vlm_budget_to_workspaces;
mod m20260601_000001_api_keys_add_app_id;
mod m20260602_000001_create_quickbooks_oauth_states;
mod m20260606_000001_create_custom_app_tracking;
mod m20260606_000002_create_compile_boundary;
mod m20260612_000001_add_logo_to_organizations;
mod m20260622_000001_create_org_subdomains;
mod m20260622_000001_create_workspace_health_state;
mod m20260623_000001_rename_procedures_to_automations;
mod m20260624_000001_create_reconcile_configs;
mod m20260624_000001_create_world_model_configs;
mod m20260624_000002_health_state_add_payload;
mod m20260630_000001_create_backfill_checkpoints;
mod m20260701_000001_add_workspace_id_to_backfill_checkpoints;
mod m20260702_000001_create_app_publish_tokens;
mod m20260702_000001_create_backfill_ranges;
mod m20260707_000001_app_builds_add_git_source;
mod m20260710_000001_health_state_add_last_smoke_at;
mod m20260712_000001_add_message_thread_indexes;
mod m20260713_000001_partner_platform;
mod m20260715_000001_app_publishing_auth;
mod m20260715_000002_oidc_used_jti;
mod m20260715_000003_publish_token_nullable_creator;
mod m20260716_000001_app_build_validation_status;
mod m20260722_000001_app_visibility_and_members;
mod m20260723_000001_metric_anomalies_seasonal_period;
mod m20260728_000001_health_state_add_alert_tracking;
mod m20260729_000001_metric_monitor_coverage;
mod m20260729_000002_metric_anomalies_event_id;
mod m20260729_000003_metric_anomalies_granularity_key;
mod m20260730_000001_org_teams_and_app_grants;
mod m20260804_000001_metric_anomalies_cohort;
mod m20260805_000001_airway_source_config;
mod m20260806_000001_platform_grants;
mod m20260806_000002_create_app_storage_usage;
mod m20260807_000001_airway_deployment_config;
mod m20260808_000001_airway_deployment_cursor_lag_floor;
mod m20260812_000001_create_simulation_definitions;
mod m20260812_000001_metric_anomalies_event_count_index;
mod m20260812_000002_create_simulation_runs;
mod m20260817_000001_create_schema_migration_definitions;
mod m20260819_000001_simulation_run_replicate;
mod m20260821_000001_view_event_roles;
mod m20260829_000001_frontline_identity;
mod m20260830_000001_oauth_states_provider;
mod m20260831_000001_world_model_events;
mod m20260901_000001_chat;
mod m20260901_000002_assignment_graph;
mod m20260901_000003_notifications;
mod m20260902_000001_simulation_run_queued_at;
mod m20260903_000001_function_result_status;
mod m20260903_000002_document_model;
mod m20260903_000003_document_search;
mod m20260904_000001_document_categories_and_review;
mod m20260904_000002_document_favorites_and_pins;
mod m20260905_000001_create_custom_app_migrations;
mod m20260906_000001_org_kiosk_devices;
mod m20260907_000001_operating_graph;
mod m20260908_000001_audit_events_append_only;
mod m20260908_000002_drop_checkpoints;
mod m20260909_000001_document_ask_sessions;
mod m20260909_000001_drop_runs;
mod m20260911_000001_function_failure_alerts;
mod m20260911_000001_kiosk_idle_timeout;
mod m20260911_000002_function_failure_fingerprint_index;
mod m20260914_000001_backfill_range_resources;
mod m20260915_000001_drop_dead_tables;
mod m20260915_000002_custom_app_migrations_store;
mod m20260922_000001_app_environments;
mod m20260925_000001_app_preflight_refusals;
mod m20260925_000002_function_success_index;
mod m20260925_000003_app_preflight_blocks;
mod m20260928_000001_drop_app_preflight_tables;
mod m20260928_000002_app_builds_add_published_via;
mod m20260928_000003_app_build_semantic_revision;
mod m20260928_000003_function_invocation_environment;
mod m20260928_000004_custom_app_migrations_target;
mod m20260928_000004_workspace_previews;
mod m20260929_000001_custom_app_activity_environment;
mod m20260929_000002_workspace_preview_runs;
mod m20260929_000003_workspace_preview_registry;
mod m20261001_000001_api_tokens;
mod m20261001_000001_app_environment_deleting_at;
mod m20261001_000002_api_token_usage;
mod m20261001_000002_function_invocation_environment_index;
mod m20261001_000003_api_token_grants;
mod m20261002_000001_app_environment_oltp_schema;
mod m20261002_000001_service_accounts;
mod m20261002_000002_oidc_trust_policies;
mod m20261003_000001_automation_runs_execution_started_at;
mod m20261003_000001_org_token_policies;
mod m20261005_000001_audit_events_token_indexes;
mod m20261005_000001_create_experiment_definitions;
mod m20261005_000001_workspace_default_branch_and_subdir;
mod m20261005_000002_create_experiment_proposals;
mod m20261005_000003_create_experiment_runs;
mod m20261006_000001_create_context_document_definitions;
mod m20261006_000001_sandbox_agent_token;
mod m20261006_000001_workspace_compile_checks;
mod m20261006_000002_metric_anomaly_notifications;
mod m20261006_000003_workspace_health_transitions;
mod m20261006_000004_custom_app_usage_reports;
mod m20261007_000001_server_keys;
mod m20261007_000002_users_email_lower_index;
mod m20261007_000003_app_builds_published_token;
mod m20261012_000001_create_experiment_results;
mod m20261013_000001_experiment_results_series;
mod m20261014_000001_app_notifications;
mod m20261014_000001_experiments_as_records;
mod m20261014_000002_platform_notification_mutes;
mod m20261015_000001_app_builds_published_to;
mod m20261015_000001_experiment_runs_retrospective;
mod m20261016_000001_experiment_designs_single_draft;
mod m20261016_000001_notification_categories;
mod m20261017_000001_app_environment_tails;
mod m20261017_000001_notification_settings;
mod m20261017_000002_app_environment_schedules_enabled;
mod m20261017_000003_app_environment_events_retained_builds;
mod m20261018_000001_experiment_runs_abort_levers;
mod m20261019_000001_create_experiment_interims;
mod m20261019_000001_function_invocation_activity_index;
mod m20261019_000002_device_tokens_web_push_keys;
mod m20261020_000001_drop_app_build_pointer_columns;
mod m20261020_000001_experiment_flips_due_at;
mod m20261021_000001_cli_device_requests;
mod m20261021_000002_cli_device_requests_approver;
mod m20261022_000001_function_invocation_calls;
mod m20261023_000001_app_custom_domains;
mod m20261023_000001_experiment_reopen_refused_retrospective;
mod m20261024_000001_function_invocation_error_kind;
mod m20261024_000002_custom_app_usage_backfill;
mod m20261024_000003_custom_app_usage_parked_since;
mod m20261026_000001_workspace_factory_grants;
mod m20261029_000001_org_home_layouts;
mod m20261030_000001_function_invocation_failure_feed_index;
mod m20261101_000001_home_user_preferences;
mod m20261101_000002_org_home_layouts_audiences;
mod m20261102_000001_app_environment_branch_columns;
mod m20261102_000005_app_environment_semantic_pin;
mod m20261102_000030_app_environment_airhouse_pin;
mod m20261103_000001_experiment_flips_retry;
mod m20261105_000001_feature_flag_targeting;
mod m20261107_000001_create_decision_definitions;
mod m20261107_000002_create_decision_runs;
mod m20261108_000001_workspace_periodic_ticks;
mod m20261108_000040_rate_limit_windows;
mod m20261108_000300_drop_dead_legacy_tables;
mod m20261109_000001_decision_runs_input_notes;
mod m20261109_000002_decision_runs_backtest;
mod m20261109_000110_workspace_default_branch_attempted_at;
mod m20261110_000001_decision_runs_entities;
mod m20261113_000001_app_secret_grants;
mod m20261113_000001_decision_builds;
mod m20261116_000001_create_compile_manifest;
mod m20261116_000001_fleet_job_claims;
mod m20261116_000001_revoke_legacy_api_keys;
mod m20261116_000001_user_ui_preferences;
mod m20261117_000002_app_publish_attempts;
mod m20261117_000010_function_invocation_recent_traces_index;
mod m20261117_000011_apps_require_second_person_to_promote;
mod m20261118_000001_app_environment_events_switch;
mod m20261118_000002_app_events;
mod m20261118_000003_app_event_delivery_budgets;
mod m20261118_000004_app_events_source_app_nullable;
mod m20261118_000005_app_event_table_watch;
mod m20261118_000010_function_invocation_parent;
mod m20261118_000011_app_events_unmirrored_by_org;
mod m20261118_000050_app_platform_access;
mod m20261118_000100_workspaces_one_per_org;
mod m20261119_000010_oidc_issuer_trust_policies;
mod m20261119_000100_custom_app_usage_purges;
mod m20261119_000200_app_events_invoker;
mod m20261120_000100_app_build_checks;
mod m20261121_000001_create_eval_test_definitions;
mod m20261122_000100_apps_promotion_checks;
mod m20261124_000001_oltp_change_relays;
mod m20261125_000001_oltp_change_relays_wake_at;
mod m20261126_000010_oltp_change_generations;
mod m20261130_000001_oltp_change_relays_min_interval;
mod m20261130_000002_catalog_apps;
mod m20261130_000003_decision_runs_listing_columns;
mod m20261201_000001_oltp_change_tenant_writers;
mod m20261201_000002_catalog_defaults;
mod m20261202_000001_audit_events_people_indexes;
mod m20261207_000001_drop_orphaned_test_run_tables;
mod m20261207_000002_drop_run_sequences_and_app_definitions;
mod m20261208_000001_decision_runs_pruned_at;
mod m20261208_000003_decision_runs_claimable_index;
mod m20261209_000001_decision_runs_claim_epoch;
mod m20261211_000001_app_llm_usage;
mod m20261211_000002_workspace_llm_usage;
mod m20261213_000001_function_invocation_created_at_index;
mod m20261213_000003_notification_delivery_attempted_at_index;
mod m20261215_000001_app_functions_paused;
mod m20261215_000002_org_kiosk_device_apps;
mod m20261215_000003_org_kiosk_device_key_and_nonces;
mod m20261216_000300_drop_stripe_webhook_events;
mod m20261216_000400_github_webhook_deliveries;
mod m20261216_000700_preview_schema_claim;
mod m20261216_000710_notification_notices_told;
mod m20261216_000720_notification_retention_indexes;
mod m20261216_000930_metric_anomalies_closed_updated_at_index;
mod m20261217_000100_isolation_run_tokens;
mod m20261218_000001_airdynamic_definitions;
mod m20261220_000001_app_function_pauses;
mod m20261220_000050_app_admins_expires_at;
mod m20261220_000100_org_team_members_orphan_cleanup;
mod m20261220_000200_access_changed_notify;
mod m20261221_000100_decision_runs_issued_at;
mod m20261223_000100_app_mail_deletions;
mod m20261223_000100_decision_level_checkpoints;

mod exported_sql;
pub use exported_sql::*;

pub struct Migrator;

#[async_trait::async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![
            Box::new(m20220101_000001_create_table::Migration),
            Box::new(m20241111_110133_add_agent_to_conversation::Migration),
            Box::new(m20241112_035850_add_message::Migration),
            Box::new(m20250307_090813_add_threads::Migration),
            Box::new(m20250318_230139_add_thread_references::Migration),
            Box::new(m20250501_215840_add_tasks::Migration),
            Box::new(m20250519_011103_add_workflow_to_threads::Migration),
            Box::new(m20250522_011451_drop_messages_and_conversations::Migration),
            Box::new(m20250523_123859_add_users_table::Migration),
            Box::new(m20250523_123900_add_user_id_to_threads::Migration),
            Box::new(m20250527_005652_create_table_messages::Migration),
            Box::new(m20250609_000001_create_api_keys_table::Migration),
            Box::new(m20250609_015141_Add_artifacts::Migration),
            Box::new(m20250611_015638_add_tokens_to_messages::Migration),
            Box::new(m20250613_090405_add_auth_fields_to_users::Migration),
            Box::new(m20250618_102934_create_github_config_table::Migration),
            Box::new(m20250624_100000_add_role_to_users::Migration),
            Box::new(m20250625_000001_add_status_to_users::Migration),
            Box::new(m20250625_151048_add_is_processing_to_thread::Migration),
            Box::new(m20250626_000001_create_secrets_table::Migration),
            Box::new(m20250708_021201_create_logs_table::Migration),
            Box::new(m20250727_150336_add_run_model::Migration),
            Box::new(m20250811_084647_add_organizations_table::Migration),
            Box::new(m20250811_084822_add_organization_users_table::Migration),
            Box::new(m20250811_085101_projects_table::Migration),
            Box::new(m20250811_090444_branches_table::Migration),
            Box::new(m20250813_071440_add_project_id_to_threads_table::Migration),
            Box::new(m20250813_071500_add_project_id_to_secrets_table::Migration),
            Box::new(m20250813_071600_add_project_id_to_runs_table::Migration),
            Box::new(m20250819_020551_add_project_id_to_api_keys_table::Migration),
            Box::new(m20250819_084109_fix_root_replay_ref_type::Migration),
            Box::new(m20250902_073902_add_active_branch_id_to_projects_table::Migration),
            Box::new(m20250902_080016_add_branch_id_to_runs_table::Migration),
            Box::new(m20250902_080217_add_project_branch_id_to_run_index_runs_table::Migration),
            Box::new(m20250923_064746_change_organization_to_workspace::Migration),
            Box::new(m20250924_015621_create_project_repos_and_update_projects::Migration),
            Box::new(m20250929_081920_create_git_namespaces_table::Migration),
            Box::new(m20251009_020233_add_run_variables_and_output::Migration),
            Box::new(m20251104_015138_add_blocks_to_message::Migration),
            Box::new(m20251204_000001_create_a2a_tasks_table::Migration),
            Box::new(m20251204_000002_create_a2a_messages_table::Migration),
            Box::new(m20251204_000003_create_a2a_task_status_table::Migration),
            Box::new(m20251204_000004_create_a2a_artifacts_table::Migration),
            Box::new(m20251219_000001_add_user_id_to_runs::Migration),
            Box::new(m20260108_000001_drop_fk_runs_project_id::Migration),
            Box::new(m20260109_000001_add_sandbox_fields_to_threads::Migration),
            Box::new(m20260302_000001_add_magic_link_to_users::Migration),
            Box::new(m20260302_000002_drop_email_verification_token::Migration),
            Box::new(m20260302_000003_drop_password_hash::Migration),
            Box::new(m20260304_000001_create_testing_tables::Migration),
            Box::new(m20260312_000001_create_run_sequences_table::Migration),
            Box::new(m20260317_000001_create_agentic_tables::Migration),
            Box::new(m20260317_000002_rename_legacy_agentic_tables::Migration),
            Box::new(m20260318_000001_add_thread_id_to_agentic_runs::Migration),
            Box::new(m20260324_000001_add_updated_by_to_secrets::Migration),
            Box::new(m20260328_000001_drop_workspace_tables::Migration),
            Box::new(m20260329_000001_add_path_to_projects::Migration),
            Box::new(m20260330_000001_add_created_by_to_projects::Migration),
            Box::new(m20260401_000001_add_owner_role::Migration),
            Box::new(m20260401_000001_add_spec_hint_to_agentic_runs::Migration),
            Box::new(m20260402_000001_add_thinking_mode_to_agentic_runs::Migration),
            Box::new(m20260402_000001_rename_projects_to_workspaces::Migration),
            Box::new(m20260408_000001_create_organizations::Migration),
            Box::new(m20260408_000002_create_org_members::Migration),
            Box::new(m20260408_000003_create_org_invitations::Migration),
            Box::new(m20260408_000004_create_workspace_members::Migration),
            Box::new(m20260408_000005_add_org_id_to_tables::Migration),
            Box::new(m20260409_000001_add_github_token_to_users::Migration),
            Box::new(m20260414_000001_drop_github_token_from_users::Migration),
            Box::new(m20260415_000001_create_github_accounts::Migration),
            Box::new(m20260415_000002_null_installation_namespace_tokens::Migration),
            Box::new(m20260416_000001_add_status_and_error_to_workspaces::Migration),
            Box::new(m20260416_000002_swap_workspace_repo_for_git_namespace::Migration),
            Box::new(m20260416_000003_drop_branches_and_workspace_repos::Migration),
            Box::new(m20260416_000001_create_observability_tables::Migration),
            Box::new(m20260424_000001_create_org_billing::Migration),
            Box::new(m20260424_000002_create_stripe_webhook_events::Migration),
            Box::new(m20260430_000001_create_feature_flags::Migration),
            Box::new(m20260528_000001_create_customer_apps_schema::Migration),
            Box::new(m20260528_000002_apps_add_repo_path::Migration),
            Box::new(m20260528_000003_create_app_builds::Migration),
            Box::new(m20260528_000004_app_builds_add_published_by::Migration),
            Box::new(m20260528_000005_apps_add_last_promoted::Migration),
            Box::new(m20260612_000001_create_app_functions::Migration),
            // Legacy single-tenant Slack tables — see module-level comment above.
            Box::new(m20251114_000002_create_slack_channel_bindings_table::Migration),
            Box::new(m20251114_000003_create_slack_user_identities_table::Migration),
            Box::new(m20251114_000004_create_slack_conversation_contexts_table::Migration),
            Box::new(m20260421_000001_drop_legacy_slack_tables::Migration),
            Box::new(m20260421_000002_create_org_secrets::Migration),
            Box::new(m20260421_000003_create_slack_installations::Migration),
            Box::new(m20260421_000004_create_slack_user_links::Migration),
            Box::new(m20260421_000005_create_slack_user_preferences::Migration),
            Box::new(m20260421_000006_create_slack_threads::Migration),
            Box::new(m20260421_000007_create_slack_oauth_states::Migration),
            Box::new(m20260422_000001_create_slack_seen_events::Migration),
            Box::new(m20260424_000001_create_slack_channel_defaults::Migration),
            Box::new(m20260427_000001_slack_oauth_state_add_channel::Migration),
            Box::new(m20260525_000001_create_metric_anomalies::Migration),
            Box::new(m20260526_000001_metric_anomalies_explain_cache::Migration),
            Box::new(m20260529_000001_add_vlm_budget_to_workspaces::Migration),
            Box::new(m20260601_000001_api_keys_add_app_id::Migration),
            Box::new(m20260602_000001_create_quickbooks_oauth_states::Migration),
            Box::new(m20260604_000001_metric_anomalies_filters::Migration),
            Box::new(m20260606_000001_create_custom_app_tracking::Migration),
            Box::new(m20260606_000002_create_compile_boundary::Migration),
            Box::new(m20260612_000001_add_logo_to_organizations::Migration),
            Box::new(m20260622_000001_create_org_subdomains::Migration),
            Box::new(m20260622_000001_create_workspace_health_state::Migration),
            Box::new(m20260623_000001_rename_procedures_to_automations::Migration),
            Box::new(m20260624_000001_create_reconcile_configs::Migration),
            Box::new(m20260624_000001_create_world_model_configs::Migration),
            Box::new(m20260624_000002_health_state_add_payload::Migration),
            Box::new(m20260630_000001_create_backfill_checkpoints::Migration),
            Box::new(m20260701_000001_add_workspace_id_to_backfill_checkpoints::Migration),
            Box::new(m20260702_000001_create_app_publish_tokens::Migration),
            Box::new(m20260702_000001_create_backfill_ranges::Migration),
            Box::new(m20260707_000001_app_builds_add_git_source::Migration),
            Box::new(m20260710_000001_health_state_add_last_smoke_at::Migration),
            Box::new(m20260712_000001_add_message_thread_indexes::Migration),
            Box::new(m20260713_000001_partner_platform::Migration),
            Box::new(m20260715_000001_app_publishing_auth::Migration),
            Box::new(m20260715_000002_oidc_used_jti::Migration),
            Box::new(m20260715_000003_publish_token_nullable_creator::Migration),
            Box::new(m20260716_000001_app_build_validation_status::Migration),
            Box::new(m20260722_000001_app_visibility_and_members::Migration),
            Box::new(m20260723_000001_metric_anomalies_seasonal_period::Migration),
            Box::new(m20260728_000001_health_state_add_alert_tracking::Migration),
            Box::new(m20260729_000001_metric_monitor_coverage::Migration),
            Box::new(m20260729_000002_metric_anomalies_event_id::Migration),
            Box::new(m20260729_000003_metric_anomalies_granularity_key::Migration),
            Box::new(m20260730_000001_org_teams_and_app_grants::Migration),
            Box::new(m20260804_000001_metric_anomalies_cohort::Migration),
            Box::new(m20260805_000001_airway_source_config::Migration),
            Box::new(m20260806_000001_platform_grants::Migration),
            Box::new(m20260806_000002_create_app_storage_usage::Migration),
            Box::new(m20260807_000001_airway_deployment_config::Migration),
            Box::new(m20260808_000001_airway_deployment_cursor_lag_floor::Migration),
            Box::new(m20260812_000001_create_simulation_definitions::Migration),
            Box::new(m20260812_000001_metric_anomalies_event_count_index::Migration),
            Box::new(m20260812_000002_create_simulation_runs::Migration),
            Box::new(m20260817_000001_create_schema_migration_definitions::Migration),
            Box::new(m20260819_000001_simulation_run_replicate::Migration),
            Box::new(m20260821_000001_view_event_roles::Migration),
            Box::new(m20260829_000001_frontline_identity::Migration),
            Box::new(m20260830_000001_oauth_states_provider::Migration),
            Box::new(m20260831_000001_world_model_events::Migration),
            Box::new(m20260901_000001_chat::Migration),
            Box::new(m20260901_000002_assignment_graph::Migration),
            Box::new(m20260901_000003_notifications::Migration),
            Box::new(m20260902_000001_simulation_run_queued_at::Migration),
            Box::new(m20260903_000001_function_result_status::Migration),
            Box::new(m20260903_000002_document_model::Migration),
            Box::new(m20260903_000003_document_search::Migration),
            Box::new(m20260904_000001_document_categories_and_review::Migration),
            Box::new(m20260904_000002_document_favorites_and_pins::Migration),
            Box::new(m20260905_000001_create_custom_app_migrations::Migration),
            Box::new(m20260906_000001_org_kiosk_devices::Migration),
            Box::new(m20260907_000001_operating_graph::Migration),
            Box::new(m20260908_000001_audit_events_append_only::Migration),
            Box::new(m20260908_000002_drop_checkpoints::Migration),
            // Date order, which is the only order that survives a merge.
            // This list IS the run order for a fresh database — an existing one
            // applies whatever `seaql_migrations` has not seen, whatever the
            // position — so putting each entry where its own date belongs is
            // what keeps a new database and an old one agreeing about the
            // schema they end up with. Merged twice now, in both directions:
            // main's `m20260908_*` landed above this branch's entry, and its
            // `m20260911_*` below.
            Box::new(m20260909_000001_document_ask_sessions::Migration),
            Box::new(m20260909_000001_drop_runs::Migration),
            Box::new(m20260911_000001_function_failure_alerts::Migration),
            Box::new(m20260911_000001_kiosk_idle_timeout::Migration),
            Box::new(m20260911_000002_function_failure_fingerprint_index::Migration),
            Box::new(m20260914_000001_backfill_range_resources::Migration),
            Box::new(m20260915_000001_drop_dead_tables::Migration),
            Box::new(m20260915_000002_custom_app_migrations_store::Migration),
            Box::new(m20260922_000001_app_environments::Migration),
            Box::new(m20260925_000001_app_preflight_refusals::Migration),
            Box::new(m20260925_000002_function_success_index::Migration),
            Box::new(m20260925_000003_app_preflight_blocks::Migration),
            Box::new(m20260928_000001_drop_app_preflight_tables::Migration),
            Box::new(m20260928_000002_app_builds_add_published_via::Migration),
            Box::new(m20260928_000003_app_build_semantic_revision::Migration),
            Box::new(m20260928_000003_function_invocation_environment::Migration),
            Box::new(m20260928_000004_custom_app_migrations_target::Migration),
            Box::new(m20260928_000004_workspace_previews::Migration),
            Box::new(m20260929_000001_custom_app_activity_environment::Migration),
            Box::new(m20260929_000002_workspace_preview_runs::Migration),
            Box::new(m20260929_000003_workspace_preview_registry::Migration),
            Box::new(m20261001_000001_app_environment_deleting_at::Migration),
            Box::new(m20261001_000002_function_invocation_environment_index::Migration),
            Box::new(m20261002_000001_app_environment_oltp_schema::Migration),
            Box::new(m20261001_000001_api_tokens::Migration),
            Box::new(m20261001_000002_api_token_usage::Migration),
            Box::new(m20261001_000003_api_token_grants::Migration),
            Box::new(m20261002_000001_service_accounts::Migration),
            Box::new(m20261002_000002_oidc_trust_policies::Migration),
            Box::new(m20261003_000001_automation_runs_execution_started_at::Migration),
            Box::new(m20261003_000001_org_token_policies::Migration),
            Box::new(m20261005_000001_audit_events_token_indexes::Migration),
            // Applied in this order. The context-document table merged first and is
            // already on deployed databases; the two below are registered after it
            // although one carries an earlier date.
            Box::new(m20261006_000001_create_context_document_definitions::Migration),
            Box::new(m20261005_000001_workspace_default_branch_and_subdir::Migration),
            Box::new(m20261006_000001_workspace_compile_checks::Migration),
            Box::new(m20261006_000002_metric_anomaly_notifications::Migration),
            Box::new(m20261006_000003_workspace_health_transitions::Migration),
            Box::new(m20261006_000001_sandbox_agent_token::Migration),
            Box::new(m20261006_000004_custom_app_usage_reports::Migration),
            Box::new(m20261007_000001_server_keys::Migration),
            Box::new(m20261007_000002_users_email_lower_index::Migration),
            Box::new(m20261007_000003_app_builds_published_token::Migration),
            Box::new(m20261014_000001_app_notifications::Migration),
            Box::new(m20261014_000002_platform_notification_mutes::Migration),
            Box::new(m20261015_000001_app_builds_published_to::Migration),
            Box::new(m20261016_000001_notification_categories::Migration),
            Box::new(m20261017_000001_notification_settings::Migration),
            Box::new(m20261017_000001_app_environment_tails::Migration),
            Box::new(m20261017_000002_app_environment_schedules_enabled::Migration),
            Box::new(m20261017_000003_app_environment_events_retained_builds::Migration),
            Box::new(m20261019_000001_function_invocation_activity_index::Migration),
            Box::new(m20261019_000002_device_tokens_web_push_keys::Migration),
            Box::new(m20261020_000001_drop_app_build_pointer_columns::Migration),
            Box::new(m20261005_000001_create_experiment_definitions::Migration),
            Box::new(m20261005_000002_create_experiment_proposals::Migration),
            Box::new(m20261005_000003_create_experiment_runs::Migration),
            Box::new(m20261012_000001_create_experiment_results::Migration),
            Box::new(m20261013_000001_experiment_results_series::Migration),
            Box::new(m20261014_000001_experiments_as_records::Migration),
            Box::new(m20261015_000001_experiment_runs_retrospective::Migration),
            Box::new(m20261016_000001_experiment_designs_single_draft::Migration),
            Box::new(m20261018_000001_experiment_runs_abort_levers::Migration),
            Box::new(m20261019_000001_create_experiment_interims::Migration),
            Box::new(m20261020_000001_experiment_flips_due_at::Migration),
            Box::new(m20261021_000001_cli_device_requests::Migration),
            Box::new(m20261021_000002_cli_device_requests_approver::Migration),
            Box::new(m20261022_000001_function_invocation_calls::Migration),
            Box::new(m20261023_000001_app_custom_domains::Migration),
            Box::new(m20261023_000001_experiment_reopen_refused_retrospective::Migration),
            Box::new(m20261024_000001_function_invocation_error_kind::Migration),
            Box::new(m20261024_000002_custom_app_usage_backfill::Migration),
            Box::new(m20261024_000003_custom_app_usage_parked_since::Migration),
            Box::new(m20261026_000001_workspace_factory_grants::Migration),
            Box::new(m20261030_000001_function_invocation_failure_feed_index::Migration),
            Box::new(m20261029_000001_org_home_layouts::Migration),
            Box::new(m20261101_000001_home_user_preferences::Migration),
            Box::new(m20261101_000002_org_home_layouts_audiences::Migration),
            Box::new(m20261102_000001_app_environment_branch_columns::Migration),
            Box::new(m20261102_000005_app_environment_semantic_pin::Migration),
            Box::new(m20261102_000030_app_environment_airhouse_pin::Migration),
            Box::new(m20261103_000001_experiment_flips_retry::Migration),
            Box::new(m20261105_000001_feature_flag_targeting::Migration),
            Box::new(m20261108_000001_workspace_periodic_ticks::Migration),
            Box::new(m20261108_000040_rate_limit_windows::Migration),
            Box::new(m20261108_000300_drop_dead_legacy_tables::Migration),
            Box::new(m20261107_000001_create_decision_definitions::Migration),
            Box::new(m20261107_000002_create_decision_runs::Migration),
            Box::new(m20261109_000001_decision_runs_input_notes::Migration),
            Box::new(m20261109_000002_decision_runs_backtest::Migration),
            Box::new(m20261109_000110_workspace_default_branch_attempted_at::Migration),
            Box::new(m20261110_000001_decision_runs_entities::Migration),
            Box::new(m20261113_000001_app_secret_grants::Migration),
            Box::new(m20261113_000001_decision_builds::Migration),
            Box::new(m20261116_000001_fleet_job_claims::Migration),
            Box::new(m20261116_000001_revoke_legacy_api_keys::Migration),
            Box::new(m20261116_000001_create_compile_manifest::Migration),
            Box::new(m20261116_000001_user_ui_preferences::Migration),
            Box::new(m20261117_000002_app_publish_attempts::Migration),
            Box::new(m20261117_000010_function_invocation_recent_traces_index::Migration),
            Box::new(m20261117_000011_apps_require_second_person_to_promote::Migration),
            Box::new(m20261118_000001_app_environment_events_switch::Migration),
            Box::new(m20261118_000002_app_events::Migration),
            Box::new(m20261118_000003_app_event_delivery_budgets::Migration),
            Box::new(m20261118_000004_app_events_source_app_nullable::Migration),
            Box::new(m20261118_000005_app_event_table_watch::Migration),
            Box::new(m20261118_000010_function_invocation_parent::Migration),
            Box::new(m20261118_000011_app_events_unmirrored_by_org::Migration),
            Box::new(m20261118_000050_app_platform_access::Migration),
            Box::new(m20261118_000100_workspaces_one_per_org::Migration),
            Box::new(m20261119_000010_oidc_issuer_trust_policies::Migration),
            Box::new(m20261119_000100_custom_app_usage_purges::Migration),
            Box::new(m20261119_000200_app_events_invoker::Migration),
            Box::new(m20261120_000100_app_build_checks::Migration),
            Box::new(m20261121_000001_create_eval_test_definitions::Migration),
            Box::new(m20261122_000100_apps_promotion_checks::Migration),
            Box::new(m20261124_000001_oltp_change_relays::Migration),
            Box::new(m20261125_000001_oltp_change_relays_wake_at::Migration),
            Box::new(m20261126_000010_oltp_change_generations::Migration),
            Box::new(m20261130_000001_oltp_change_relays_min_interval::Migration),
            Box::new(m20261130_000002_catalog_apps::Migration),
            Box::new(m20261130_000003_decision_runs_listing_columns::Migration),
            Box::new(m20261201_000001_oltp_change_tenant_writers::Migration),
            Box::new(m20261201_000002_catalog_defaults::Migration),
            Box::new(m20261202_000001_audit_events_people_indexes::Migration),
            Box::new(m20261207_000001_drop_orphaned_test_run_tables::Migration),
            Box::new(m20261207_000002_drop_run_sequences_and_app_definitions::Migration),
            Box::new(m20261208_000001_decision_runs_pruned_at::Migration),
            Box::new(m20261208_000003_decision_runs_claimable_index::Migration),
            Box::new(m20261209_000001_decision_runs_claim_epoch::Migration),
            Box::new(m20261211_000001_app_llm_usage::Migration),
            Box::new(m20261211_000002_workspace_llm_usage::Migration),
            Box::new(m20261213_000001_function_invocation_created_at_index::Migration),
            Box::new(m20261213_000003_notification_delivery_attempted_at_index::Migration),
            Box::new(m20261215_000001_app_functions_paused::Migration),
            Box::new(m20261215_000002_org_kiosk_device_apps::Migration),
            Box::new(m20261215_000003_org_kiosk_device_key_and_nonces::Migration),
            Box::new(m20261216_000300_drop_stripe_webhook_events::Migration),
            Box::new(m20261216_000400_github_webhook_deliveries::Migration),
            Box::new(m20261216_000700_preview_schema_claim::Migration),
            Box::new(m20261216_000710_notification_notices_told::Migration),
            Box::new(m20261216_000720_notification_retention_indexes::Migration),
            Box::new(m20261216_000930_metric_anomalies_closed_updated_at_index::Migration),
            Box::new(m20261217_000100_isolation_run_tokens::Migration),
            Box::new(m20261218_000001_airdynamic_definitions::Migration),
            Box::new(m20261220_000001_app_function_pauses::Migration),
            Box::new(m20261220_000050_app_admins_expires_at::Migration),
            Box::new(m20261220_000100_org_team_members_orphan_cleanup::Migration),
            Box::new(m20261220_000200_access_changed_notify::Migration),
            Box::new(m20261221_000100_decision_runs_issued_at::Migration),
            Box::new(m20261223_000100_app_mail_deletions::Migration),
            Box::new(m20261223_000100_decision_level_checkpoints::Migration),
        ]
    }

    oxy_migration_tolerance::tolerate_schema_ahead!();
}
