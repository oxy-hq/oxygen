//! Where a sandbox's `ctx.oltp` lands when its planes ask for an OLTP branch
//! of its own: which sandboxes ask ([`own_branch_mode`]), and the port the
//! function gate asks for the home through ([`EnvBranchHomes`]).
//!
//! The home is read from the branch resolver the call connects through, which
//! is a store client this crate may not name, so the gate asks a port. Its one
//! implementation forwards to the environment branches' own reading
//! (`custom_apps_env_branch::home::home_for`); `oxy-server` wires it
//! (custom-apps split C6-prep). The answer is the same one: a branch that is
//! not there, not ready, or cut in the other mode is a refusal that names its
//! fix ([`EnvBranchUnready`](super::EnvBranchUnready)), never staging's schema
//! or production.

use async_trait::async_trait;
use entity::apps;
use oxy_shared::custom_app_environment::AppEnvironment;
use oxy_shared::custom_apps_planes::OltpMode;
use sea_orm::{DatabaseConnection, DbErr};

use super::{EnvPolicy, OltpHome};

/// The mode of a sandbox whose planes ask for an OLTP branch of its own
/// (`branch` or `empty`). Staging never does, and neither does a sandbox on
/// `schema`: both keep the org's staging branch.
pub fn own_branch_mode(policy: &EnvPolicy) -> Option<OltpMode> {
    let mode = policy.planes()?.oltp;
    let sandbox = matches!(policy.environment(), AppEnvironment::Dev { .. });
    (sandbox && mode != OltpMode::Schema).then_some(mode)
}

/// The home of a sandbox's `ctx.oltp` on a branch of its own.
#[async_trait]
pub trait EnvBranchHomes: Send + Sync {
    /// The home of `environment`'s `ctx.oltp` when its planes' `mode` asks for
    /// a branch ([`own_branch_mode`]): the branch when it is ready and cut in
    /// that mode, else the refusal that names the fix.
    ///
    /// `Err` is a lookup that failed, a `schema` mode (not a branch's), or a
    /// row that names production's own database: the caller refuses the run
    /// rather than start it on a home it could not finish deciding.
    async fn home_for(
        &self,
        db: &DatabaseConnection,
        app: &apps::Model,
        environment: &AppEnvironment,
        mode: OltpMode,
    ) -> Result<OltpHome, DbErr>;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The plane decides for a sandbox alone: `branch` and `empty` of a
    /// sandbox ask for a branch; `schema` does not; staging and production
    /// never do, whatever the planes they are handed say.
    #[test]
    fn only_a_sandbox_on_branch_or_empty_asks_for_its_own_branch() {
        use oxy_shared::custom_apps_planes::PlaneSpec;
        let policy = |environment: AppEnvironment, oltp: &str| {
            let planes = PlaneSpec::parse(&serde_json::json!({ "oltp": oltp }))
                .expect("a mode")
                .resolve(&environment)
                .expect("planes");
            EnvPolicy::for_environment(environment).with_planes(planes)
        };
        let sandbox = || AppEnvironment::parse("dev-a1").expect("a sandbox");
        for (oltp, asks) in [
            ("branch", Some(OltpMode::Branch)),
            ("empty", Some(OltpMode::Empty)),
            ("schema", None),
        ] {
            assert_eq!(own_branch_mode(&policy(sandbox(), oltp)), asks, "{oltp}");
            assert_eq!(
                own_branch_mode(&policy(AppEnvironment::Staging, oltp)),
                None,
                "staging {oltp}"
            );
        }
        let production = EnvPolicy::production();
        assert_eq!(
            own_branch_mode(&production),
            None,
            "production has no planes"
        );
    }
}
