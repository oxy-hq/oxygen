//! What `oxy serve` and `oxy worker` both need from the composition root to
//! boot, as one required port (domain G-root-a part 2, audit B7).
//!
//! Both boots run the same checks and the same migration sequence, with the
//! process role, the deployment config, the role manifest, the migrator, the
//! master key and the notifications seam between them. Those are `oxy-server`'s
//! own (or tier 3), so this crate may not name them: `oxy-server` implements
//! [`BootHost`] over them, and [`crate::serve`] and [`crate::worker`] call it.
//!
//! Each method is one call, or one run of calls, the bodies made inline before
//! the move, with the same arguments and in the same order. The host is
//! required, never an `Option`: a boot that is not handed one does not compile.
//!
//! `?Send`: both boots run on `main`'s `block_on`, never on a spawned task, so
//! no future here has to be `Send`, as none had to before the move.

use async_trait::async_trait;
use oxy_platform::db::establish_connection;
use oxy_shared::errors::OxyError;
use oxy_shared::fleet_role::Role;

/// The boot steps `oxy serve` and `oxy worker` share. Implemented by
/// `oxy-server` (`commands::serve::ServeComposition`,
/// `commands::worker::WorkerComposition`).
#[async_trait(?Send)]
pub trait BootHost {
    /// The deployment config (`boot_config::init`, its error prefixed with the
    /// command), then the process role from `OXY_ROLE` (`oxy worker` defaults
    /// it to `worker`). Exactly once, first thing in the boot.
    fn init_config_and_role(&mut self) -> Result<Role, OxyError>;

    /// For the role just declared: the shared-state settings a fleet role needs
    /// (`shared_state_check::check_process_env`), then the sign-in provider
    /// (`auth_provider_check::check`). `local`: `oxy serve --local`.
    fn check_process_env(&self, role: Role, local: bool) -> Result<(), OxyError>;

    /// The notifications seam (`SurfaceSeams::notifications`): refuse a
    /// composition without it, then install it over the binary's run queue.
    /// `Ok(true)` when hooks are installed and no push transport is configured,
    /// so the boot logs that notifications are inbox-only.
    fn install_notifications(&mut self) -> Result<bool, OxyError>;

    /// In Kubernetes: the master key from `server_keys` (sealed by KMS). Run
    /// before migrations, and again after them for a database that had no
    /// `server_keys` yet.
    async fn load_master_key(&self) -> Result<(), OxyError>;

    /// `OXY_SKIP_MIGRATIONS`: a dedicated migrator already ran the schema.
    fn skip_migrations_requested(&self) -> bool;

    /// The database migrations `oxy migrate` runs.
    async fn run_migrations(&self, enterprise: bool) -> Result<(), OxyError>;

    /// Refuse a key that cannot open what this database's secrets were sealed
    /// with. After migrations: the check value lives in `server_keys`.
    async fn check_encryption_key(&self) -> Result<(), OxyError>;

    /// The notifications seam's after-migrations hook (the settings
    /// reconcile). Best-effort.
    async fn after_migrations(&self);

    /// airway's process-wide `GlobalConfig`, from the singleton
    /// `airway_deployment_config` row (`oxy_api_airway::boot`). Never fails.
    async fn install_airway_deployment_tier(&self);

    /// The product observability store and its span bridge
    /// (`observability_boot::finalize`). No-op when no backend is configured.
    async fn finalize_observability(&self);
}

/// Load the feature-flag cache and start its refresh. Shared by `oxy serve`
/// and `oxy worker`, which runs the same flag-gated compile path
/// (`compile_config_gate`) and would otherwise read every flag at its registry
/// default — the rollout gates off — for the life of the pod.
pub async fn init_feature_flags() -> Result<(), OxyError> {
    // `cache::init` opens its own connection (through `establish_connection`,
    // its `FlagDb` port), starts the refresh, and does the first load. FAIL-FAST
    // (`?`): an unloaded cache reads the registry default for every flag,
    // whatever an operator stored, so serve must not take requests then.
    oxy_feature_flags::cache::init(establish_connection).await
}
