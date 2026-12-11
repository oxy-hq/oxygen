//! Which build production runs, per app: what another domain asks before it
//! reads what an app's live build declares (its notification catalogue, the
//! platform actions its functions ask for).
//!
//! "Live" is the build production's **functions** run: production's own build,
//! or, for an app never promoted, staging's, unless a sandbox agent token
//! published that one, and then nothing. The rule is the custom-apps domain's
//! (`env_resolve::EnvironmentBuilds::production_runs`); a caller asks it here
//! rather than restating it. Implemented by `oxy-custom-apps`
//! (`env_resolve::PointerLiveBuilds`); `oxy-server` hands it to each caller as
//! a required router argument, state field or task dependency.

use std::collections::HashMap;

use async_trait::async_trait;
use uuid::Uuid;

/// The build production runs, per app, read against the caller's database.
///
/// The error is the database's own (`Error`), so a caller that surfaced the
/// database's error before surfaces the same one, word for word.
#[async_trait]
pub trait LiveBuilds<Db: Sync>: Send + Sync {
    /// What a failed read says: the database's error.
    type Error: Send;

    /// The build production runs for each of `app_ids`: production's build,
    /// else a never-promoted app's staging build that no sandbox agent token
    /// published. Every id asked for is a key; `None` means no live build. One
    /// read of the apps' environments and one of the fallbacks' marks for the
    /// whole batch.
    async fn live_builds(
        &self,
        db: &Db,
        app_ids: &[Uuid],
    ) -> Result<HashMap<Uuid, Option<Uuid>>, Self::Error>;
}
