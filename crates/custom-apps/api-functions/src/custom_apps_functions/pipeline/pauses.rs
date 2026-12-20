//! The operator pauses an admitted function is held by: the app's switch and
//! the function's own pause, both read from the app row the caller resolved.

use chrono::{DateTime, Utc};
use entity::apps;
use oxy_custom_apps_runtime::function_pauses::{FunctionPauses, PauseTrigger};

use super::{Door, Held, PrepareError};

/// Both pauses, app first.
pub(super) fn refuse_a_paused(
    app: &apps::Model,
    function_name: &str,
    door: &Door<'_>,
    now: DateTime<Utc>,
) -> Result<(), PrepareError> {
    refuse_a_paused_app(app, now)?;
    refuse_a_paused_function(app, function_name, pause_trigger(door), now)
}

/// The app's own functions switch (`apps.functions_paused`), read from the
/// row the caller resolved, so it costs nothing. A route call's row may come
/// from the resolution cache, so another replica sees a change within its
/// TTL (`CACHE_TTL`, 60 s, the `Retry-After` the refusal asks for); a queued
/// run's row is read fresh. A switch whose note (`"*"` in
/// `apps.function_pauses`) has expired no longer holds.
pub(super) fn refuse_a_paused_app(
    app: &apps::Model,
    now: DateTime<Utc>,
) -> Result<(), PrepareError> {
    let pauses = FunctionPauses::from_json(&app.function_pauses);
    if pauses.app_paused(app.functions_paused, now) {
        tracing::warn!(app = %app.id, org = %app.org_id, "function refused: the app's functions are paused");
        return Err(PrepareError::Held(Held::AppPaused));
    }
    Ok(())
}

/// One function's own pause (`apps.function_pauses`), read from the same row
/// as the app's switch. A `schedule` scope holds only a cron fire.
pub(super) fn refuse_a_paused_function(
    app: &apps::Model,
    function_name: &str,
    trigger: PauseTrigger,
    now: DateTime<Utc>,
) -> Result<(), PrepareError> {
    let pauses = FunctionPauses::from_json(&app.function_pauses);
    if pauses.function_pause(function_name, trigger, now).is_some() {
        tracing::warn!(app = %app.id, org = %app.org_id, function = function_name, "function refused: the function is paused");
        return Err(PrepareError::Held(Held::FunctionPaused));
    }
    Ok(())
}

/// How the door's run started, as a pause's scope reads it: only a queued
/// cron fire is a scheduled one.
pub(super) fn pause_trigger(door: &Door<'_>) -> PauseTrigger {
    match door {
        Door::Route { .. } => PauseTrigger::Other,
        Door::Queued { trigger } => PauseTrigger::of_queued(*trigger),
    }
}
