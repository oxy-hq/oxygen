//! Whether an event's listener still takes it, before anything runs
//! (`delivery::deliver`).

use entity::apps;
use oxy_custom_apps::calls::SendTarget;
use oxy_custom_apps::env_resolve::resolve_function_environment;
use oxy_custom_apps_data::events::OxyEvent;
use sea_orm::{DbErr, EntityTrait};

use super::event_name;
use crate::app_function_executor::JobArgs;
use crate::custom_apps_functions::queued_admission::QueuedTrigger;
use oxy_custom_apps_data::event_store::subscriptions;

/// Whether the listener runs: [`admit`]'s answer.
pub(super) enum Admitted {
    Run,
    /// Never: kill the delivery with this reason.
    Kill(String),
    /// Not this time (the subscription could not be read): the attempt fails.
    Failed(String),
}

/// Whether `envelope`'s listener still takes it.
///
/// A directed event (`ctx.apps.send`) names its function and has no
/// subscription to check; its admission ("callable") is decided when it runs
/// (`queued_admission`). The name and the task's trigger must agree: a
/// send-named event queued as anything else, or a call-triggered task of an
/// ordinary event or of another function, is killed, not run.
pub(super) async fn admit(job: &JobArgs, envelope: &OxyEvent) -> Admitted {
    let send = SendTarget::parse(&event_name(envelope));
    let calls = !needs_subscription(job.trigger);
    if calls
        && send
            .as_ref()
            .is_some_and(|t| t.function == job.function_name)
    {
        return Admitted::Run;
    }
    if calls || send.is_some() {
        return Admitted::Kill(format!(
            "{} is not a send to {}, but the task says it is one or the name does",
            envelope.event_type, job.function_name
        ));
    }
    match listener_subscribes(job, &envelope.event_type).await {
        Ok(true) => Admitted::Run,
        Ok(false) => Admitted::Kill(format!(
            "listener no longer subscribes to {}",
            envelope.event_type
        )),
        Err(e) => Admitted::Failed(format!("could not read the listener's subscription: {e}")),
    }
}

/// Whether the job's function, in the build its environment serves now, still
/// subscribes to `event_type`: the app row (gone: no), the build its
/// environment serves (none: no), then the build's own declaration
/// ([`subscriptions::listener_subscribes`]). Any read error is an `Err`.
async fn listener_subscribes(job: &JobArgs, event_type: &str) -> Result<bool, DbErr> {
    let Some(app) = apps::Entity::find_by_id(job.app_id).one(&job.db).await? else {
        return Ok(false);
    };
    let build_id = resolve_function_environment(&job.db, &app, &job.environment)
        .await?
        .build_id;
    subscriptions::listener_subscribes(&job.db, build_id, &job.function_name, event_type).await
}

/// Whether a delivery run by `trigger` is to a function that must still
/// subscribe to the event: an event's listener does; a call (a delivered send)
/// is to a function that listens to nothing.
pub(super) fn needs_subscription(trigger: QueuedTrigger) -> bool {
    trigger != QueuedTrigger::Call
}
