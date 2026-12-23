//! Files handed to another app's function (`ctx.apps.call` and `ctx.apps.send`
//! with `{ files }`): the callee's side of the question, then the copies.
//!
//! The host checked that the caller may read its own storage and named the
//! keys; the call or send passed every check it has without files. What is
//! asked here, before anything is written: the callee may read them (its own
//! `storage.read`), they fit the limits of a call, and the callee's storage has
//! room, as for any write of its own (the org's quota in production, the
//! environment's cap elsewhere). The copies then go to the callee's silo in the
//! run's environment (`storage::handoff`), under its own `storage.retention`.
//!
//! **A handoff that does not go through leaves nothing.** [`Copies`] deletes
//! what it wrote unless [`Copies::keep`] is called, whatever ends it: a failed
//! copy, a budget that ran out, a caller that was stopped. The copying runs in
//! a task of its own that finishes what it started, so nothing is written after
//! the cleanup. The exception is a send with a `key`: its copies belong to
//! every send of that key, one of which may be queued already, so they stay and
//! the next one uses them.

use entity::{app_builds, app_events, app_functions, apps};
use oxy_custom_apps::calls::{CallErrorKind, function_callable};
use oxy_custom_apps::env_resolve::resolve_function_environment;
use oxy_custom_apps::function_access::FunctionAccess;
use oxy_custom_apps::manifest::retention_policy_from_build_manifest;
use oxy_custom_apps::storage::environment_limits::SiloMeter;
use oxy_custom_apps::storage::handoff::{self, Plan};
use oxy_custom_apps::storage::quota;
use oxy_custom_apps_runtime::app_calls::{HandedOver, NamedFiles, SentFiles};
use oxy_shared::custom_apps_planes::storage::StorageError;
use oxy_shared::custom_apps_planes::storage::handoff::{HandedFile, Handoff};
use oxy_surface_core::custom_app_environment::AppEnvironment;
use sea_orm::{DatabaseConnection, DbErr, EntityTrait};
use sentry::SentryFutureExt;
use tracing::Instrument;
use uuid::Uuid;

use super::FunctionManifestEntry;
use super::call_run::CallFailure;
use super::function_cache;

/// The function files are handed to, in the build its environment serves.
pub(super) struct Callee<'a> {
    pub db: &'a DatabaseConnection,
    pub app: &'a apps::Model,
    pub environment: &'a AppEnvironment,
    pub function: &'a str,
    /// The function's own entry: whether it reads storage.
    pub manifest: &'a FunctionManifestEntry,
    /// The build's whole manifest: how long the copies are kept.
    pub build_manifest: Option<&'a serde_json::Value>,
}

/// One handoff to a [`Callee`].
pub(super) struct Order {
    pub files: NamedFiles,
    /// The sending app's slug, which names the prefix.
    pub sender: String,
    pub id: Uuid,
    /// A send with a `key`: its copies may be there already, and stay.
    pub repeats: bool,
}

/// The copies of one handoff, deleted when dropped unless kept.
pub(super) struct Copies {
    pub files: Vec<HandedFile>,
    written: Vec<String>,
}

impl Copies {
    /// They are the callee's now.
    pub(super) fn keep(mut self) -> Vec<HandedFile> {
        self.written.clear();
        std::mem::take(&mut self.files)
    }

    /// Delete them now, before the refusal is answered.
    pub(super) async fn discard(mut self) {
        discard(std::mem::take(&mut self.written)).await;
    }
}

impl Drop for Copies {
    fn drop(&mut self) {
        let written = std::mem::take(&mut self.written);
        // No runtime left is a server that is stopping: as below.
        if !written.is_empty()
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            // Spawned, not a TaskSpec: one delete of a call that was stopped.
            // A replica that dies here leaves copies nothing points at. They stay
            // in the callee's storage, counted in its quota, unless its
            // `storage.retention` has a rule that covers `from/`; no app has one
            // by default. At most one call's files (50 MiB), and rare enough that
            // a sweep is not worth its machinery.
            runtime.spawn(
                discard(written)
                    .in_current_span()
                    .bind_hub(sentry::Hub::current()),
            );
        }
    }
}

/// The status of a run that found no isolate, so no code of the callee's ran.
const NEVER_RAN: &str = "shed";

/// Once the callee's run ended as `status`: a run that never started was told
/// of no files, so its copies (`handed`) go. Any other owns them, failed or not.
pub(super) async fn after_run(status: &str, handed: Vec<String>) {
    if status == NEVER_RAN {
        discard(handed).await;
    }
}

/// Delete copies nobody was told of.
async fn discard(written: Vec<String>) {
    if written.is_empty() {
        return;
    }
    if let Err(error) = handoff::discard(&written).await {
        tracing::warn!(%error, files = written.len(), "app calls: files of a call that did not go through were not deleted");
    }
}

/// Copy `order`'s files to `callee`, or refuse with nothing written.
pub(super) async fn hand_over(callee: &Callee<'_>, order: Order) -> Result<Copies, CallFailure> {
    if !callee.manifest.storage_read() {
        return Err(refused(format!(
            "{}/{} cannot be sent files: it does not declare `storage.read` (add \"storage\": \
             {{ \"read\": true }} to its oxy-app.json entry)",
            callee.app.slug, callee.function
        )));
    }
    let to = Handoff::new(callee.app.id, callee.environment, &order.sender, order.id);
    let NamedFiles { source, keys } = &order.files;
    let plan = handoff::plan(source, keys, &to, order.repeats)
        .await
        .map_err(failure)?;
    admit_bytes(callee, &to, plan.bytes_to_copy())
        .await
        .map_err(failure)?;
    let retention = retention_policy_from_build_manifest(callee.build_manifest, callee.app.id);
    let copying = async move {
        let written = if order.repeats {
            Vec::new()
        } else {
            plan.keys_to_write()
        };
        // Armed before the first copy: every way out but `keep` deletes them.
        let copies = Copies {
            files: Vec::new(),
            written,
        };
        carry_out(plan, to, retention, copies).await
    };
    // A task of its own: a caller that stops waiting drops the answer, and the
    // copies in it, only once the last copy has landed.
    tokio::spawn(copying.in_current_span().bind_hub(sentry::Hub::current()))
        .await
        .map_err(|e| failed(format!("the files were not copied: {e}")))?
}

async fn carry_out(
    plan: Plan,
    to: Handoff,
    retention: oxy_custom_apps::storage::RetentionPolicy,
    mut copies: Copies,
) -> Result<Copies, CallFailure> {
    match handoff::carry_out(&plan, &to, &retention).await {
        Ok(files) => {
            copies.files = files;
            Ok(copies)
        }
        Err(e) => {
            copies.discard().await;
            Err(failure(e))
        }
    }
}

/// Room for `incoming` more bytes in the callee's storage, held to what a
/// write of the callee's own is.
async fn admit_bytes(callee: &Callee<'_>, to: &Handoff, incoming: u64) -> Result<(), StorageError> {
    if incoming == 0 {
        return Ok(());
    }
    if to.silo().is_production() {
        quota::check_write_allowed(callee.db, callee.app.org_id, incoming).await
    } else {
        SiloMeter::default().admit(to.silo(), incoming).await
    }
}

/// Copy the files of a `ctx.apps.send` before it is queued. The target is
/// resolved in `environment` now, as the relay will resolve it again: a target
/// that could not take the files is refused here, not after they were copied.
/// `for_a_person` is whether the send is delivered as one.
pub(super) async fn hand_over_send(
    db: &DatabaseConnection,
    environment: &AppEnvironment,
    for_a_person: bool,
    send: SentFiles,
) -> Result<HandedOver, CallFailure> {
    let (function, build) = target(db, environment, &send).await?;
    let spec = function.manifest_json.as_ref();
    let access = FunctionAccess::of_spec(spec);
    if access.refuses_a_person_run(for_a_person) {
        return Err(refused(format!(
            "{}/{} declares `access`, which gates its route: it cannot be sent to for a person",
            send.app.slug, send.function
        )));
    }
    if send.keyed && already_relayed(db, send.event_id).await? {
        return Ok(HandedOver::AlreadySent);
    }
    let manifest: FunctionManifestEntry = spec
        .and_then(|j| serde_json::from_value(j.clone()).ok())
        .unwrap_or_default();
    let callee = Callee {
        db,
        app: &send.app,
        environment,
        function: &send.function,
        manifest: &manifest,
        build_manifest: build.manifest_json.as_ref(),
    };
    let order = Order {
        files: send.files,
        sender: send.sender,
        id: send.event_id,
        repeats: send.keyed,
    };
    // Kept from here: the event is written next, and a write whose answer is
    // lost may still have landed.
    let copies = hand_over(&callee, order).await?;
    Ok(HandedOver::Copied(copies.keep()))
}

/// Whether the event is stored already: its first send is on its way, or
/// delivered, and its copies are the target's to keep or delete.
async fn already_relayed(db: &DatabaseConnection, event_id: Uuid) -> Result<bool, CallFailure> {
    let event = app_events::Entity::find_by_id(event_id).one(db).await;
    Ok(event.map_err(lookup)?.is_some())
}

/// The function a send names, in the build `environment` serves, once it is
/// found and may be called.
async fn target(
    db: &DatabaseConnection,
    environment: &AppEnvironment,
    send: &SentFiles,
) -> Result<(app_functions::Model, app_builds::Model), CallFailure> {
    let (app, name) = (&send.app, &send.function);
    let build_id = resolve_function_environment(db, app, environment)
        .await
        .map_err(lookup)?
        .build_id
        .ok_or_else(|| {
            let text = format!("{} has no build in the {environment} environment", app.slug);
            CallFailure::of(CallErrorKind::NotDeployed, text)
        })?;
    let missing = || {
        let text = format!("{}/{name}: no such function in the live build", app.slug);
        CallFailure::of(CallErrorKind::NotFound, text)
    };
    let function = function_cache::function_row(db, app.id, build_id, name)
        .await
        .map_err(lookup)?
        .ok_or_else(missing)?;
    if !function_callable(function.manifest_json.as_ref()) {
        let text = format!("{}/{name} is not marked `\"callable\": true`", app.slug);
        return Err(CallFailure::of(CallErrorKind::NotCallable, text));
    }
    let build = app_builds::Entity::find_by_id(build_id)
        .one(db)
        .await
        .map_err(lookup)?
        .ok_or_else(missing)?;
    Ok((function, build))
}

fn refused(text: impl Into<String>) -> CallFailure {
    CallFailure::of(CallErrorKind::Refused, text)
}

fn failed(text: impl Into<String>) -> CallFailure {
    CallFailure::of(CallErrorKind::Failed, text)
}

fn lookup(e: DbErr) -> CallFailure {
    failed(format!("could not look up the send's target: {e}"))
}

/// A storage error as the caller's: the store's own trouble is a failure,
/// everything else is about the files it named.
fn failure(e: StorageError) -> CallFailure {
    match e {
        StorageError::S3(_) | StorageError::Io(_) | StorageError::NotConfigured(_) => {
            failed(format!("the files were not copied: {e}"))
        }
        _ => refused(format!("the files were not sent: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use oxy_custom_apps::storage::{PutOptions, RetentionPolicy, list, put};
    use oxy_shared::custom_apps_planes::storage::Silo;

    use super::*;

    /// One file in a callee's storage, and the copies that own it.
    async fn copied() -> (Silo, Copies, tempfile::TempDir) {
        let state = tempfile::tempdir().expect("a state dir");
        // SAFETY: nextest runs each test in its own process.
        unsafe {
            std::env::remove_var("OXY_CUSTOMER_APPS_STORAGE_S3_BUCKET");
            std::env::set_var("OXY_STATE_DIR", state.path());
        }
        let silo = Silo::for_environment(Uuid::new_v4(), &AppEnvironment::Production);
        let kept = RetentionPolicy::default();
        let made = put(
            &silo,
            "from/a/b/1-c",
            b"c".to_vec(),
            PutOptions::default(),
            &kept,
        )
        .await;
        let key = made.expect("put").key;
        let copies = Copies {
            files: Vec::new(),
            written: vec![key],
        };
        (silo, copies, state)
    }

    /// A run that found no isolate leaves no files; one that ran and failed does.
    #[tokio::test]
    async fn only_a_run_that_never_started_loses_its_files() {
        let (silo, copies, _state) = copied().await;
        let handed = copies.written.clone();
        copies.keep();
        for ran in ["success", "failed", "timeout", "cancelled"] {
            after_run(ran, handed.clone()).await;
            assert_eq!(held(&silo).await, 1, "{ran}");
        }
        after_run("shed", handed).await;
        assert_eq!(held(&silo).await, 0);
    }

    /// One file cannot be copied: the one that could is deleted before the
    /// refusal is answered.
    #[tokio::test]
    async fn a_copy_that_fails_takes_the_others_with_it() {
        let (source, copies, _state) = copied().await;
        copies.keep();
        let kept = RetentionPolicy::default();
        let options = PutOptions::default();
        let gone = put(&source, "gone.txt", b"g".to_vec(), options, &kept).await;
        let gone = gone.expect("put").key;
        let good = list(&source, Some("from/"), None, None)
            .await
            .expect("list");
        let keys = [good.objects[0].key.clone(), gone.clone()];
        let production = AppEnvironment::Production;
        let to = Handoff::new(Uuid::new_v4(), &production, "inbox", Uuid::new_v4());
        let plan = handoff::plan(&source, &keys, &to, false)
            .await
            .expect("plan");
        oxy_custom_apps::storage::delete(&source, &[gone])
            .await
            .expect("delete");

        let silo = to.silo().clone();
        let copies = Copies {
            files: Vec::new(),
            written: plan.keys_to_write(),
        };
        let refused = carry_out(plan, to, kept, copies).await;
        assert!(refused.is_err());
        assert_eq!(held(&silo).await, 0);
    }

    async fn held(silo: &Silo) -> usize {
        list(silo, None, None, None)
            .await
            .expect("list")
            .objects
            .len()
    }

    /// A caller that stopped waiting drops the copies, and they are deleted.
    #[tokio::test]
    async fn dropped_copies_are_deleted_and_kept_ones_are_not() {
        let (silo, copies, _state) = copied().await;
        copies.keep();
        tokio::task::yield_now().await;
        assert_eq!(held(&silo).await, 1);

        let (silo, copies, _state) = copied().await;
        drop(copies);
        let gone = async {
            while held(&silo).await > 0 {
                tokio::task::yield_now().await;
            }
        };
        let gone = tokio::time::timeout(Duration::from_secs(20), gone).await;
        gone.expect("the dropped copy is deleted");
    }
}
