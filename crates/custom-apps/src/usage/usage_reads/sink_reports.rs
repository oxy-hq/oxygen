//! [`AppUsageReports`], the weekly report's driver port, over this module's
//! report reads: what `oxy-api-billing` reads usage through, so it names no
//! custom-apps core (custom-apps contracts PR 4).

use std::collections::HashSet;
use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use oxy_custom_apps_contracts::usage_report::{
    AppUsageReports, ReportApp, ReportUsage, ReportWindow, UsageReadError,
};
use sea_orm::{DatabaseConnection, DbErr};
use uuid::Uuid;

use super::{Reads, apps_seen_before, report_usage};
use crate::usage_airhouse::UsageSink;

/// [`AppUsageReports`] over the workspaces' Airhouse behind `sink`, and Oxy's
/// Postgres. The one implementation; `oxy-server` builds it over its usage
/// sink.
pub struct SinkAppUsageReports {
    sink: Arc<dyn UsageSink>,
}

impl SinkAppUsageReports {
    pub fn new(sink: Arc<dyn UsageSink>) -> Self {
        Self { sink }
    }
}

/// The store's error, in its own words: the port's error is its `Display`.
fn read_error(e: DbErr) -> UsageReadError {
    UsageReadError(e.to_string())
}

#[async_trait]
impl AppUsageReports<DatabaseConnection> for SinkAppUsageReports {
    async fn report_usage(
        &self,
        db: &DatabaseConnection,
        apps: &[ReportApp],
        window: ReportWindow,
    ) -> Result<ReportUsage, UsageReadError> {
        let reads = Reads {
            db,
            sink: self.sink.as_ref(),
        };
        report_usage(reads, apps, window).await.map_err(read_error)
    }

    async fn apps_seen_before(
        &self,
        db: &DatabaseConnection,
        apps: &[ReportApp],
        before: DateTime<Utc>,
    ) -> Result<HashSet<Uuid>, UsageReadError> {
        let reads = Reads {
            db,
            sink: self.sink.as_ref(),
        };
        apps_seen_before(reads, apps, before)
            .await
            .map_err(read_error)
    }
}
