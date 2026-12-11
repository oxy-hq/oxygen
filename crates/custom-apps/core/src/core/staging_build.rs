//! The build staging now serves, as a move that made it serve the build hands
//! it on: to staging's migrations (`oxy-api-custom-apps`'
//! `custom_apps_nonproduction::staging_task`) and to the build's checks
//! ([`crate::build_checks::queue::after_staging_move`]). Pure vocabulary, here
//! since domain CA3 so both can name it.

use uuid::Uuid;

/// The build a publish queues staging's migrations for.
#[derive(Clone, Copy, Debug)]
pub struct StagingBuild<'a> {
    pub app_id: Uuid,
    pub app_slug: &'a str,
    /// The app's workspace: where the run is filed, and whose Airhouse the
    /// sibling schema lives in.
    pub workspace_id: Uuid,
    pub org_id: Uuid,
    pub build_pk: Uuid,
}
