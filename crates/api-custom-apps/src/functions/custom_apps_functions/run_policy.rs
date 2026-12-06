//! **The one place a run's [`EnvPolicy`] is assembled.**
//!
//! `environment_gate::admit` decides *whether* a run happens and hands back
//! the environment's bare policy. What that policy still needs comes from the
//! database and from the build that will run: where `ctx.oltp` lands, the
//! semantic revision the build pins, the `env` keys it shares with
//! production, and where its warehouse writes are mapped. A route call and a
//! queued run used to gather those separately, and the queued path gathered
//! fewer — fine while a queued run was production-only, wrong the day a check
//! runs in an environment: a check must run under the policy a route call in
//! the same environment gets, or a pass predicts nothing.
//!
//! **Production asks nothing.** Every one of these is ignored by a production
//! policy (`with_semantic_pin`, `with_shared_env`, `with_destinations`,
//! `environment_gate::with_planes`, `environment_gate::with_oltp_home`), so production returns its admission's
//! policy as it stands, with no query — the hottest path stays exactly as it
//! was, and a database blip there cannot fail a production run.
//!
//! **Outside production a lookup failure is an error**, never a fallback: the
//! caller refuses the run rather than start it under a thinner policy. So is a
//! row whose planes cannot be read, and an environment whose semantic branch
//! has not compiled (both `GateError::Refused`): a plane whose home is not
//! ready is refused, never routed elsewhere.

use std::collections::BTreeSet;

use entity::{app_builds, apps};
use sea_orm::DatabaseConnection;

use super::environment_gate::{self, Admission, GateError};
use oxy_custom_apps::nonproduction_destinations::destinations_from_build_manifest;
use oxy_custom_apps::shared_env::effective_shared_env;
use oxy_custom_apps_runtime::env_policy::{EnvBranchHomes, EnvPolicy, SecretsHome};

/// The policy `admission`'s run of `build` executes under.
///
/// Production: the admission's own policy. Otherwise, in order: the modes of
/// the environment's planes, the org's OLTP staging branch, the effective
/// semantic pin (the build's own, else the environment's), the `env` keys both
/// this build and production's mark `shared`, and the build's
/// `nonProduction.destinations`.
pub(crate) async fn build(
    (db, homes): (&DatabaseConnection, &dyn EnvBranchHomes),
    admission: Admission,
    app: &apps::Model,
    build: &app_builds::Model,
) -> Result<EnvPolicy, GateError> {
    if admission.policy.is_production() {
        return Ok(admission.policy);
    }
    // The planes first: the one place both are called, so every path that
    // runs a function reads the row before it asks where `ctx.oltp` lands.
    let admission = environment_gate::with_planes(db, admission, app).await?;
    let admission = environment_gate::with_oltp_home((db, homes), admission, app).await?;
    let manifest = build.manifest_json.as_ref();
    // An environment on its own secrets path reads nothing from production,
    // so there is no build of production's to consult.
    let own_only = admission
        .policy
        .homes()
        .is_some_and(|homes| homes.secrets == SecretsHome::OwnOnly);
    let shared = if own_only {
        BTreeSet::new()
    } else {
        effective_shared_env(db, app, admission.policy.environment(), manifest).await
    };
    Ok(with_effective_pin(db, admission.policy, app, build)
        .await?
        .with_shared_env(shared)
        // Where a non-production write to a customer warehouse lands, from the
        // manifest that shipped with this build.
        .with_destinations(destinations_from_build_manifest(manifest, app.id)))
}

/// `policy`, reading the semantic model `build` (or, failing that, the
/// environment) pins. Only a node built with the isolate reads the pin; one
/// built without it never runs the function.
#[cfg(feature = "custom-app-functions")]
async fn with_effective_pin(
    db: &DatabaseConnection,
    policy: EnvPolicy,
    app: &apps::Model,
    build: &app_builds::Model,
) -> Result<EnvPolicy, GateError> {
    super::pin_gate::with_effective_pin(db, policy, app.id, build.id)
        .await
        .map_err(GateError::Refused)
}

#[cfg(not(feature = "custom-app-functions"))]
async fn with_effective_pin(
    _db: &DatabaseConnection,
    policy: EnvPolicy,
    _app: &apps::Model,
    _build: &app_builds::Model,
) -> Result<EnvPolicy, GateError> {
    Ok(policy)
}

#[cfg(test)]
mod tests {
    use futures::FutureExt;
    use oxy_surface_core::custom_app_environment::AppEnvironment;
    use uuid::Uuid;

    use super::*;
    use crate::custom_apps_env_resolve::ResolvedEnvironment;
    use crate::custom_apps_functions::environment_gate::Entrance;

    fn app_row() -> apps::Model {
        let now = chrono::Utc::now().fixed_offset();
        apps::Model {
            visibility: "org".to_string(),
            id: Uuid::from_u128(9),
            slug: "x".to_string(),
            name: "X".to_string(),
            org_id: Uuid::from_u128(7),
            project_id: Uuid::nil(),
            branch: "main".to_string(),
            source_repo: String::new(),
            status: "created".to_string(),
            source_type: "s3".to_string(),
            source_config: serde_json::json!({}),
            bootstrap_pr_url: None,
            last_synced_at: None,
            manifest_override: None,
            published_at: None,
            repo_path: None,
            last_promoted_by: None,
            last_promoted_at: None,
            require_second_person_to_promote: false,
            promotion_checks: None,
            created_at: now,
            updated_at: now,
        }
    }

    /// A build whose manifest declares everything a non-production policy
    /// reads: a shared `env` key and a warehouse mapping.
    fn build_row() -> app_builds::Model {
        serde_json::from_value(serde_json::json!({
            "id": Uuid::from_u128(2),
            "app_id": Uuid::from_u128(9),
            "build_id": "b-2",
            "s3_prefix": "customer-apps/x/builds/b-2/",
            "manifest_json": {
                "env": { "API_URL": { "shared": true } },
                "nonProduction": { "destinations": { "clickhouse": "clickhouse_staging" } },
            },
            "created_at": chrono::Utc::now().fixed_offset(),
            "published_by": null,
            "published_via": null,
            "source_repo": null,
            "commit_sha": null,
            "source_branch": null,
            "validation_status": "passed",
            "validation_detail": null,
            "semantic_revision_id": Uuid::from_u128(5),
        }))
        .expect("an app_builds row")
    }

    fn admitted(environment: AppEnvironment, entrance: Entrance) -> Admission {
        environment_gate::admit(
            &ResolvedEnvironment {
                environment,
                build_id: Some(Uuid::from_u128(2)),
            },
            entrance,
        )
        .expect("admitted")
    }

    /// Neither test reaches a sandbox's own branch: production asks nothing,
    /// and staging never has a branch of its own.
    struct UnusedHomes;

    #[async_trait::async_trait]
    impl EnvBranchHomes for UnusedHomes {
        async fn home_for(
            &self,
            _: &DatabaseConnection,
            _: &apps::Model,
            _: &AppEnvironment,
            _: oxy_shared::custom_apps_planes::OltpMode,
        ) -> Result<oxy_custom_apps_runtime::env_policy::OltpHome, sea_orm::DbErr> {
            unreachable!("no environment here has an OLTP branch of its own")
        }
    }

    /// Production is the admission's policy untouched, with no query: the
    /// connection is disconnected, so any statement panics. The build's pin,
    /// shared keys and mapping are all there to be (wrongly) picked up.
    #[tokio::test]
    async fn run_policy_for_production_is_the_admission_policy_and_asks_nothing() {
        let db = DatabaseConnection::default();
        for entrance in [
            Entrance::Queued,
            Entrance::Route {
                non_production_reach: false,
            },
        ] {
            let policy = build(
                (&db, &UnusedHomes),
                admitted(AppEnvironment::Production, entrance),
                &app_row(),
                &build_row(),
            )
            .await
            .expect("production needs no lookup");
            assert_eq!(policy, EnvPolicy::production(), "{entrance:?}");
            assert_eq!(policy.semantic_pin(), None, "production never reads a pin");
            assert_eq!(policy.mapped_destination("clickhouse"), None);
        }
    }

    /// Outside production the policy is looked up, and a run never proceeds
    /// on a policy it could not finish: with no database the answer is an
    /// error (or the disconnected fake's panic) — not a production policy,
    /// and not the bare one either.
    #[tokio::test]
    async fn run_policy_outside_production_fails_rather_than_run_on_a_thinner_policy() {
        let db = DatabaseConnection::default();
        let staging = admitted(
            AppEnvironment::Staging,
            Entrance::Route {
                non_production_reach: true,
            },
        );
        let outcome = std::panic::AssertUnwindSafe(build(
            (&db, &UnusedHomes),
            staging,
            &app_row(),
            &build_row(),
        ))
        .catch_unwind()
        .await;
        assert!(
            !matches!(outcome, Ok(Ok(_))),
            "a staging policy needs the OLTP branch lookup; without it the run must not start"
        );
    }
}
