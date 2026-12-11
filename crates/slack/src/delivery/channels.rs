//! [`SlackChannels`]: a post to a channel the caller names, as the org's bot.

use std::sync::Arc;

use async_trait::async_trait;
use oxy_slack_contracts::SlackError;
use oxy_slack_contracts::channels::{ChannelPostError, SlackChannelPoster, SlackChannels};
use sea_orm::DatabaseConnection;
use uuid::Uuid;

use super::SlackDelivery;
use crate::config::SlackConfig;
use crate::installations::InstallationsService;
use crate::poster::SlackPoster;

#[async_trait]
impl SlackChannels<DatabaseConnection> for SlackDelivery {
    async fn open(
        &self,
        db: &DatabaseConnection,
        org_id: Uuid,
    ) -> Result<Option<Box<dyn SlackChannelPoster>>, SlackError> {
        let Some((_installation, bot_token)) =
            InstallationsService::active_with_token(db, self.secrets.as_ref(), org_id)
                .await
                .map_err(|e| SlackError(e.to_string()))?
        else {
            return Ok(None);
        };
        Ok(Some(Box::new(OrgChannels {
            poster: self.poster.clone(),
            bot_token,
        })))
    }

    fn links_base_url(&self) -> Option<String> {
        SlackConfig::cached()
            .as_runtime()
            .map(|config| config.app_base_url.clone())
    }
}

/// The org's bot token, posting through the poster.
struct OrgChannels {
    poster: Arc<dyn SlackPoster>,
    bot_token: String,
}

#[async_trait]
impl SlackChannelPoster for OrgChannels {
    async fn post(
        &self,
        channel: &str,
        text: &str,
        blocks: &serde_json::Value,
    ) -> Result<(), ChannelPostError> {
        self.poster
            .post(&self.bot_token, channel, text, blocks)
            .await
            .map_err(|e| ChannelPostError {
                refusal: e.refusal,
                detail: e.detail,
            })
    }
}
