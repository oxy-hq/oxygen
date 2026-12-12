//! The publish entry points the tests drive, over the publisher `oxy-server`'s
//! seam builds (`crate::publisher`), reached through `oxy-server`'s door
//! (`custom_apps_publish_door`): the publish, the promote's steps and the
//! reconciles run exactly as the routes run them. Shared by
//! `oxy-api-custom-apps`' group (through its `publishing`), `oxy-server`'s
//! group and the publish piece's own (custom-apps split C10b).

use oxy_server::custom_apps_publish_door::custom_apps_publish::{
    self as real, PublishError, PublishInput, PublishResult, PublishTarget,
};

/// [`real::publish`]: the app's channels.
pub(crate) async fn publish(input: PublishInput) -> Result<PublishResult, PublishError> {
    real::publish(&crate::publisher(), input).await
}

/// [`real::publish_to`]: `target`.
#[allow(dead_code)]
pub(crate) async fn publish_to(
    input: PublishInput,
    target: PublishTarget,
) -> Result<PublishResult, PublishError> {
    real::publish_to(&crate::publisher(), input, target).await
}
