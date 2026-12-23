//! The files of a delivered `ctx.apps.send`, checked before its function runs.
//!
//! A send waits in the org's OLTP store, which the sending app can write, and
//! the relay never reads a body. So the list is trusted twice over: it must be
//! the one the host signed for this event (`sent_files::open`), and every key
//! must be under the prefix of the **verified** sender for this event, in the
//! storage of the app and environment the delivery runs in
//! ([`Handoff::holds`]). The second does not lean on the first: whatever wrote
//! the row, a function is never pointed at another of its own files, or at one
//! another app sent. Anything else kills the delivery.

use entity::apps;
use oxy_custom_apps::calls::SendTarget;
use oxy_custom_apps_data::events::OxyEvent;
use oxy_custom_apps_data::events::sent_files::{SentWith, open};
use oxy_shared::custom_apps_planes::storage::handoff::{HandedFile, Handoff};
use oxy_surface_core::custom_app_environment::AppEnvironment;
use sea_orm::EntityTrait;

use super::event_name;
use crate::app_function_executor::JobArgs;
use crate::app_function_executor::sender::NotRun;

/// The files that came with `envelope`, its data left as the body that was
/// sent. An event that carries none is left as it is, and asks nothing.
pub(super) async fn take(
    job: &JobArgs,
    envelope: &mut OxyEvent,
) -> Result<Vec<HandedFile>, NotRun> {
    let carries = SendTarget::parse(&event_name(envelope)).is_some_and(|send| send.with_files);
    if !carries {
        return Ok(Vec::new());
    }
    let app = apps::Entity::find_by_id(job.app_id).one(&job.db).await;
    let app = app
        .map_err(|e| NotRun::Retry(format!("could not read the app the files are for: {e}")))?
        .ok_or_else(|| NotRun::Refused("the app the files are for is gone".into()))?;
    checked(&app, &job.environment, envelope).map_err(NotRun::Refused)
}

/// [`take`] for an event that carries files, delivered to `app` in
/// `environment`.
fn checked(
    app: &apps::Model,
    environment: &AppEnvironment,
    envelope: &mut OxyEvent,
) -> Result<Vec<HandedFile>, String> {
    let refused = |why: &str| format!("the files of this send were refused: {why}");
    let sent_in = envelope.environment.clone();
    let event_type = envelope.event_type.clone();
    let with = SentWith {
        org_id: app.org_id,
        event_id: envelope.id,
        environment: &sent_in,
        event_type: &event_type,
    };
    let (body, files) = open(&crate::master_key(), &with, envelope.data.take()).map_err(refused)?;
    let sender = envelope.source.trim_start_matches("/apps/");
    let ours = Handoff::new(app.id, environment, sender, envelope.id);
    if !files.iter().all(|file| ours.holds(&file.key)) {
        return Err(refused(
            "a key is not under this sender's prefix in this app's storage",
        ));
    }
    envelope.data = body;
    Ok(files)
}
