//! The `AlertSender` port's fake for the router tests: records what would
//! have been posted. These tests never reach Slack.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use oxy_api_cameras::routes;
use oxy_cameras::service::alerts::AlertSender;
use oxy_shared::errors::OxyError;
use sea_orm::DatabaseConnection;

#[derive(Default)]
pub struct RecordingAlerts {
    /// `(bot_token, channel, text)` per post.
    pub posts: Mutex<Vec<(String, String, String)>>,
}

impl RecordingAlerts {
    pub fn shared() -> Arc<Self> {
        Arc::new(Self::default())
    }
}

#[async_trait]
impl AlertSender for RecordingAlerts {
    async fn post_alert(&self, bot_token: &str, channel: &str, text: &str) -> Result<(), OxyError> {
        self.posts
            .lock()
            .unwrap()
            .push((bot_token.into(), channel.into(), text.into()));
        Ok(())
    }
}

/// The operator tree as the router tests mount it, with a fresh fake.
pub fn workspace_routes(db: DatabaseConnection) -> axum::Router {
    routes::workspace_routes(
        db,
        RecordingAlerts::shared(),
        oxy_platform::secrets::PlatformOrgSecretStore::shared(),
        oxy_api_cameras::airhouse::shared(),
    )
}
