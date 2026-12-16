//! The delivery ids the GitHub webhook has acted on, so a redelivery is a
//! no-op (`github_webhook_deliveries`, migration
//! `m20261216_000400_github_webhook_deliveries`).
//!
//! GitHub sends each delivery with an `X-GitHub-Delivery` GUID, and a
//! redelivery carries the original's. The compile enqueue's own dedupe does
//! not make a repeated `push` harmless on its own: it holds while the first
//! compile is in flight or once the head has a ready revision, but a
//! redelivery after that compile ended without one (failed past its backoff,
//! or cancelled) compiles the commit again, and a redelivered push for an
//! older commit that was never compiled queues a promoting compile of it,
//! which rolls the workspace back from a newer commit already served (the
//! worker's `superseded_since` orders by when a compile was *asked for*, and
//! the redelivery asks now).
//!
//! [`claim`] is one `INSERT … ON CONFLICT DO NOTHING`, so two replicas racing
//! on one id agree on a single winner. A delivery whose handling fails is
//! [`release`]d, so GitHub's "Redeliver" retries it. Rows past
//! [`RETENTION_DAYS`] are deleted at each claim, as the kiosk device nonces
//! are: GitHub offers redelivery of the last 3 days, so a week covers it.

use chrono::{DateTime, Duration, Utc};
use sea_orm::sea_query::OnConflict;
use sea_orm::{ActiveValue::Set, ColumnTrait, DatabaseConnection, DbErr, EntityTrait, QueryFilter};

/// How long a delivery id is remembered.
pub const RETENTION_DAYS: i64 = 7;

/// The longest delivery id kept. GitHub's is a 36-character GUID; the header is
/// not covered by the body's signature, so anything longer is not GitHub's and
/// is treated as absent rather than stored.
pub const MAX_DELIVERY_ID_LEN: usize = 128;

/// One delivery the webhook acted on.
pub mod row {
    use sea_orm::entity::prelude::*;

    #[sea_orm::model]
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel, Eq)]
    #[sea_orm(table_name = "github_webhook_deliveries")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub delivery_id: String,
        pub event: String,
        pub received_at: DateTimeWithTimeZone,
    }

    impl ActiveModelBehavior for ActiveModel {}
}

/// The delivery id of a request, when it carries a usable one.
pub fn delivery_id(header: Option<&str>) -> Option<&str> {
    header
        .map(str::trim)
        .filter(|id| !id.is_empty() && id.len() <= MAX_DELIVERY_ID_LEN)
}

/// Record `delivery_id` as acted on: `true` the first time, `false` when it
/// already was (the caller answers without acting). Drops the ids past the
/// retention window first.
pub async fn claim(
    db: &DatabaseConnection,
    delivery_id: &str,
    event: &str,
    now: DateTime<Utc>,
) -> Result<bool, DbErr> {
    row::Entity::delete_many()
        .filter(row::Column::ReceivedAt.lt(now - Duration::days(RETENTION_DAYS)))
        .exec(db)
        .await?;
    let inserted = row::Entity::insert(row::ActiveModel {
        delivery_id: Set(delivery_id.to_string()),
        event: Set(event.to_string()),
        received_at: Set(now.into()),
    })
    .on_conflict(
        OnConflict::column(row::Column::DeliveryId)
            .do_nothing()
            .to_owned(),
    )
    .exec_without_returning(db)
    .await?;
    Ok(inserted == 1)
}

/// Forget `delivery_id`, so a redelivery of it is acted on: the handling it
/// was claimed for failed.
pub async fn release(db: &DatabaseConnection, delivery_id: &str) -> Result<(), DbErr> {
    row::Entity::delete_many()
        .filter(row::Column::DeliveryId.eq(delivery_id))
        .exec(db)
        .await
        .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_github_guid_is_a_delivery_id() {
        let guid = "72d3162e-cc78-11e3-81ab-4c9367dc0958";
        assert_eq!(delivery_id(Some(guid)), Some(guid));
        assert_eq!(delivery_id(Some(" 72d3162e ")), Some("72d3162e"));
    }

    #[test]
    fn an_absent_blank_or_oversized_header_is_no_delivery_id() {
        assert_eq!(delivery_id(None), None);
        assert_eq!(delivery_id(Some("")), None);
        assert_eq!(delivery_id(Some("   ")), None);
        let long = "x".repeat(MAX_DELIVERY_ID_LEN + 1);
        assert_eq!(delivery_id(Some(&long)), None);
        let longest = "x".repeat(MAX_DELIVERY_ID_LEN);
        assert_eq!(delivery_id(Some(&longest)), Some(longest.as_str()));
    }
}
