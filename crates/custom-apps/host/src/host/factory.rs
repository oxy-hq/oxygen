//! [`ProjectFunctionHostFactory`]: the one production [`FunctionHostFactory`]
//! (custom-apps functions split F3, K3). `oxy-server` builds it with the
//! process's query executor, the host ports and the Layer-1 preagg cache; the
//! functions surface asks it for a run's host and the decision code for a
//! decision module's loaders' host, and neither names [`ProjectFunctionHost`].

use std::sync::Arc;

use sea_orm::EntityTrait;
use uuid::Uuid;

use oxy_custom_apps::org_owner::org_owner;
use oxy_custom_apps_runtime::env_policy::EnvPolicy;
use oxy_custom_apps_runtime::function_ctx::{CtxReach, InvocationIdentity, RunOutcome};
use oxy_custom_apps_runtime::function_host::FunctionHost;
use oxy_custom_apps_runtime::function_host_factory::{
    DecisionLoaderSpec, FunctionHostFactory, HostDraft, HostRun, HostSpec, OpenedHost,
};
use oxy_custom_apps_runtime::host_error::HostErrorKind;
use oxy_surface_core::function_seam::{FunctionProjectContext, FunctionQueryExecutor};
use oxy_surface_core::operating_graph::reach::{Caller, Reach, reach_of};
use oxy_surface_core::preagg_cache_ctx::PreaggCacheCtx;

/// The capability gates the run's manifest entry and build grant.
mod capabilities;

use super::apps_op::ChainScope;
use super::{FunctionCapabilities, HostPorts, ProjectFunctionHost};
use capabilities::{FunctionManifestEntry, manifest_capabilities};

/// Builds every function host of this process over its query executor, the
/// ports every host carries and the Layer-1 preagg cache.
pub struct ProjectFunctionHostFactory {
    query_exec: Arc<dyn FunctionQueryExecutor>,
    ports: HostPorts,
    /// What a run's `ctx.semantic` resolves rollups through. A decision
    /// module's loaders never do ([`FunctionHostFactory::decision_loader`]).
    preagg: PreaggCacheCtx,
}

impl ProjectFunctionHostFactory {
    /// The factory, as the port.
    pub fn port(
        query_exec: Arc<dyn FunctionQueryExecutor>,
        ports: HostPorts,
        preagg: PreaggCacheCtx,
    ) -> Arc<dyn FunctionHostFactory> {
        Arc::new(Self {
            query_exec,
            ports,
            preagg,
        })
    }
}

/// A run that failed on the platform's side before the isolate started: an
/// `error` with no response and a backend kind, as it always recorded.
fn failed_before_the_run(message: String) -> RunOutcome {
    (
        "error",
        Some(message),
        String::new(),
        0u16,
        None,
        Some(HostErrorKind::Backend),
        None,
    )
}

#[async_trait::async_trait]
impl FunctionHostFactory for ProjectFunctionHostFactory {
    async fn begin(&self, spec: HostSpec) -> Result<Box<dyn HostDraft>, RunOutcome> {
        // The entry as the admission parsed it: one that does not parse
        // declares nothing.
        let entry: FunctionManifestEntry = spec
            .function_manifest
            .as_ref()
            .and_then(|j| serde_json::from_value(j.clone()).ok())
            .unwrap_or_default();
        let caps = capabilities::for_the_caller(
            manifest_capabilities(
                &entry,
                &spec.app,
                &spec.build,
                spec.install_store.as_deref(),
            ),
            spec.identity_kind,
            spec.device_location,
        );
        // §11.3 allowlist — databases `ctx.warehouse.*` may write to.
        let write_destinations = entry.write_destinations();
        let proj_ctx =
            resolve_project_context(&self.query_exec, &spec, write_destinations.is_empty()).await?;
        Ok(Box::new(ProjectHostDraft {
            proj_ctx,
            query_exec: self.query_exec.clone(),
            ports: self.ports.clone(),
            preagg: self.preagg.clone(),
            db: spec.db,
            app: spec.app,
            actor: spec.user_id,
            caps,
            write_destinations,
        }))
    }

    /// A decision belongs to no app, so its loaders read as the workspace: the
    /// semantic model and the warehouse, with the org owner as the actor and
    /// the system's reach (`appRole: admin`), whoever started the run. Every
    /// app store (`ctx.oltp`, `ctx.airhouse`, storage, secrets) is closed, and
    /// the host is `reading_only`, so even a read op cannot write. Every
    /// environment reads production's model, and no rollup cache: a staging
    /// run differs in the decision build it opens, not in the data its
    /// loaders read.
    async fn decision_loader(
        &self,
        spec: DecisionLoaderSpec,
    ) -> Result<Arc<dyn FunctionHost>, String> {
        let spawn = |what: &str, e: &dyn std::fmt::Display| format!("{what}: {e}");
        let db = oxy_platform::db::establish_connection()
            .await
            .map_err(|e| spawn("no database", &e))?;
        let workspace = entity::prelude::Workspaces::find_by_id(spec.project_id)
            .one(&db)
            .await
            .map_err(|e| spawn("workspace lookup failed", &e))?
            .ok_or_else(|| spawn("workspace lookup failed", &"not found"))?;
        let owner = org_owner(&db, spec.org_id)
            .await
            .map_err(|e| spawn("no actor", &e))?;
        // As a schedule: the owner's id, no workspace role (the reader).
        let proj_ctx = self
            .query_exec
            .build_project_context(&workspace, owner, spec.project_id, None)
            .await
            .map_err(|()| spawn("could not build the workspace context", &"see the logs"))?;
        let reach = reach_of(
            Caller {
                system: true,
                app_admin: true,
                member: false,
            },
            &[],
        );
        // What the loaders' reads are traced and audited as.
        let label = format!("decision:{}", spec.decision);
        let identity = InvocationIdentity {
            invocation_id: Uuid::new_v4(),
            function_name: label.clone(),
            mode: DECISION_MODE.to_string(),
            request_id: None,
            app_slug: label,
            user_id: None,
            user_email: None,
            credential_token_id: None,
        };
        Ok(Arc::new(
            ProjectFunctionHost::new(
                proj_ctx,
                self.query_exec.clone(),
                (db, self.ports.clone()),
                Vec::new(),
                spec.project_id,
                // No app: the decision's own namespace stands in for the id an
                // app's audit rows carry. Every store keyed by it is closed below.
                spec.namespace,
                spec.org_id,
                owner,
                spec.decision,
                loader_caps(),
                Default::default(),
                reach,
                identity,
                EnvPolicy::production(),
            )
            .reading_only(),
        ))
    }
}

/// The `mode` a decision loader's reads are traced and audited under.
const DECISION_MODE: &str = "decision";

/// Every manifest gate closed: no app stores, no secrets, no storage, no email.
/// Semantic and warehouse reads need none.
fn loader_caps() -> FunctionCapabilities {
    FunctionCapabilities::default()
}

/// A run's host with its project context resolved, waiting for the run's facts.
struct ProjectHostDraft {
    proj_ctx: Arc<dyn FunctionProjectContext>,
    query_exec: Arc<dyn FunctionQueryExecutor>,
    ports: HostPorts,
    preagg: PreaggCacheCtx,
    db: sea_orm::DatabaseConnection,
    app: entity::apps::Model,
    actor: Uuid,
    caps: FunctionCapabilities,
    write_destinations: Vec<String>,
}

impl HostDraft for ProjectHostDraft {
    fn finish(self: Box<Self>, run: HostRun) -> OpenedHost {
        let HostRun {
            reach,
            identity,
            policy,
            fallback_secrets,
            read_through_fallback,
            shared_secrets,
            event,
            chain,
            person,
        } = run;
        let Self {
            proj_ctx,
            query_exec,
            ports,
            preagg,
            db,
            app,
            actor,
            caps,
            write_destinations,
        } = *self;
        let airhouse_schema = caps.airhouse.schema();
        let chain_scope = ChainScope::of(chain, event.as_ref());
        let host = ProjectFunctionHost::new(
            proj_ctx,
            query_exec,
            (db, ports),
            write_destinations,
            app.project_id,
            app.id,
            app.org_id,
            actor,
            app.name,
            caps,
            preagg,
            reach_of_ctx(reach),
            identity,
            // The keys `ctx.env` took from production through the shared
            // fallback travel with the policy: `ctx.secrets.set` refuses them.
            // So are the keys it read from a workspace secret shared with the
            // app, in every environment.
            policy
                .with_read_through_fallback(read_through_fallback)
                .with_shared_secrets(shared_secrets),
        )
        .with_fallback_secrets(fallback_secrets)
        .with_event_cause(event)
        .with_chain_scope(chain_scope)
        .with_person(person);
        OpenedHost {
            host: Arc::new(host),
            airhouse_schema,
        }
    }
}

/// The operating graph's [`Reach`] from `ctx.user.reach`, field for field (the
/// inverse of the surface's `ctx_shapes::ctx_reach`).
fn reach_of_ctx(reach: CtxReach) -> Reach {
    let CtxReach {
        everywhere,
        via,
        locations,
    } = reach;
    Reach {
        everywhere,
        via,
        locations,
    }
}

/// Resolve the project context (connectors) from the app's workspace, with
/// the invoking user's workspace role when the run may need write authority.
/// Three sequential reads (the role needs the workspace's org, the context
/// needs the role), run beside the identity facts rather than ahead of them.
///
/// The role is resolved so an app function can WRITE to an airhouse-managed
/// database when the person invoking it may. Without one every function got a
/// Reader credential and the first real write failed with "Permission denied:
/// Reader role cannot execute Update statements". Reads were unaffected, which
/// is why it went unnoticed for so long: `ctx.warehouse.query` is a Reader
/// operation, so the entire read path worked and only writes were denied.
///
/// ONLY on the user path (`should_resolve_role`). A system run (schedule /
/// Airway step / manual job) carries the ORG OWNER's user id because the
/// invocation row needs a non-null FK — not because an owner asked for
/// anything — and resolving a role from it would mint an Admin credential for
/// everything that fires on a timer. That is a larger grant than this is for,
/// so those runs keep the Reader default and cannot write airhouse.
///
/// A SYNTHESIZED Owner is dropped. The middleware keeps that third value
/// precisely so guards that must never accept an Oxy operator acting as the
/// tenant can tell one from a real member — and minting a credential that
/// WRITES the customer's warehouse is such a guard. An assume-role session is
/// explicit, time-boxed and reason-logged, so honouring it here would be
/// defensible; it is refused because it was never considered when this was
/// written, and the rest fails closed: staff reading a tenant's airhouse still
/// works, and staff needing to write it should hold real membership rather
/// than acquire write authority as a side effect of invoking an app function.
async fn resolve_project_context(
    query_exec: &Arc<dyn FunctionQueryExecutor>,
    spec: &HostSpec,
    no_write_destinations: bool,
) -> Result<Arc<dyn FunctionProjectContext>, RunOutcome> {
    use entity::prelude::Workspaces;

    let failed = failed_before_the_run;
    let workspace = match Workspaces::find_by_id(spec.app.project_id)
        .one(&spec.db)
        .await
    {
        Ok(Some(ws)) => ws,
        Ok(None) => return Err(failed("workspace not found".into())),
        Err(e) => return Err(failed(format!("workspace lookup failed: {e}"))),
    };
    let workspace_role = if should_resolve_role(
        spec.identity_kind,
        workspace.org_id.is_some(),
        no_write_destinations,
    ) {
        let org_id = workspace.org_id.expect("checked by should_resolve_role");
        // Resolved by the workspace runtime's middleware rule, through the
        // executor the composition root installed (domain S3-7).
        query_exec
            .resolve_caller_role(
                &spec.db,
                workspace.id,
                org_id,
                // A caller with no email carries `""`, and that fails CLOSED. The
                // only thing the callee does with it is `assume::may_act_as`, which
                // checks it against the staff allow-list and the partner grants — an
                // empty string matches neither, so an emailless caller gets real
                // membership or nothing, never synthesized authority.
                &spec.caller,
            )
            .await
            // A synthesized Owner is dropped (see above).
            .filter(|(_, is_global_override)| !is_global_override)
            .map(|(role, _)| role)
    } else {
        None
    };

    // The row read at the top of this function stands in for the revision
    // lookup. Built by the executor (the data plane's composition root), so the
    // host depends on `FunctionProjectContext`, not on `agentic_wiring`: the
    // concrete `OxyProjectContext` is named nowhere in this module.
    query_exec
        .build_project_context(
            &workspace,
            spec.user_id,
            spec.app.project_id,
            workspace_role,
        )
        .await
        .map_err(|()| failed("could not build workspace context".into()))
}

/// Whether to look up the invoking user's workspace role before building the
/// project context.
///
/// Only `airhouse_managed` consults that role, and only to decide whether the
/// credential the broker mints may write. So this answers one question: could
/// this invocation possibly need write authority?
///
/// Three ways the answer is no, and each saves two sequential DB round-trips on
/// the pre-isolate path a caller is waiting on:
///
/// * **A system run.** Schedule, Airway step and manual job runs carry the ORG
///   OWNER's user id because the invocation row needs a non-null FK, not
///   because an owner asked for anything. Resolving a role from it would hand
///   every cron tick an Admin credential.
/// * **A workspace with no org.** There is no membership to resolve.
/// * **A function that declared no write destinations.** §11.3 already denies
///   `ctx.warehouse.{exec,insert,upsert}` and `ctx.tx` for it, checked before
///   any connector is built — so a role would buy nothing. It also keeps the
///   least-privilege Reader credential as a second, independent layer over the
///   read surfaces for read-only apps: `ctx.warehouse.query` is deliberately
///   NOT behind the write allowlist, so for those apps this is the layer.
pub(super) fn should_resolve_role(
    identity_kind: oxy_custom_apps_runtime::function_ctx::CtxIdentityKind,
    has_org: bool,
    no_write_destinations: bool,
) -> bool {
    use oxy_custom_apps_runtime::function_ctx::CtxIdentityKind;
    // A device is never given a workspace role: it is not a member of
    // anything, and its run reaches the app's own data (`ctx.oltp`,
    // `ctx.airhouse`) as a frontline worker's call does, with the Reader
    // default for a customer warehouse.
    let person = match identity_kind {
        CtxIdentityKind::User => true,
        CtxIdentityKind::System | CtxIdentityKind::Device => false,
    };
    person && has_org && !no_write_destinations
}

#[cfg(test)]
mod role_resolution_tests {
    // Fully qualified, not `use super::…`: the custom-apps boundary test
    // resolves a `use` against the FILE's module path and does not model nested
    // `mod` blocks, so `super::` from here reads one level above this module —
    // and reports a violation that is not one.
    use crate::host::factory::should_resolve_role;
    use oxy_custom_apps_runtime::function_ctx::CtxIdentityKind;

    #[test]
    fn a_user_invoking_a_write_capable_function_resolves_a_role() {
        assert!(should_resolve_role(CtxIdentityKind::User, true, false));
    }

    #[test]
    fn a_system_run_never_does() {
        // The policy this pins: a schedule / Airway step / manual job carries
        // the org owner's id for FK reasons only, so resolving from it would
        // give every timer an Admin airhouse credential. This is the part of
        // the change a future refactor is most likely to "simplify" away.
        assert!(!should_resolve_role(CtxIdentityKind::System, true, false));
        // Nor a device's: it holds no role anywhere to resolve.
        assert!(!should_resolve_role(CtxIdentityKind::Device, true, false));
    }

    #[test]
    fn a_read_only_function_does_not_pay_for_a_role_it_cannot_use() {
        // No write destinations means §11.3 denies every write surface anyway.
        assert!(!should_resolve_role(CtxIdentityKind::User, true, true));
    }

    #[test]
    fn a_workspace_with_no_org_has_no_membership_to_resolve() {
        assert!(!should_resolve_role(CtxIdentityKind::User, false, false));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxy_custom_apps_runtime::env_policy::Capability;

    #[test]
    fn decision_loaders_open_no_app_store() {
        let caps = loader_caps();
        for closed in [
            Capability::Oltp,
            Capability::Airhouse,
            Capability::SecretsWrite,
            Capability::EmailSend,
            Capability::StorageWrite,
            Capability::StorageRead,
            Capability::Notify,
            Capability::Decisions,
        ] {
            assert!(!caps.allows(closed), "{closed:?} stays closed");
        }
        assert!(
            !caps.allows(Capability::Llm),
            "a loader never spends a model"
        );
        assert!(caps.allows(Capability::None), "semantic reads need no gate");
    }

    /// The host is given back the reach the isolate was told.
    #[test]
    fn reach_of_ctx_keeps_every_field() {
        let ctx = CtxReach {
            everywhere: true,
            via: Some("app-admin"),
            locations: vec![Uuid::from_u128(1)],
        };
        assert_eq!(
            reach_of_ctx(ctx),
            Reach::everywhere("app-admin", vec![Uuid::from_u128(1)])
        );
    }
}
