//! The surface's catalogue-reading functions with the custom-apps `LiveBuilds`
//! port already handed in ([`live`], `PointerLiveBuilds`, as `oxy-server`
//! hands it), each under its module's own path and with the signature the
//! tests call. Everything else of each module is re-exported unchanged.

use oxy_api_notifications::catalog::live::{CatalogReads, LiveBuildsPort};
use oxy_authz::AuthenticatedUser;
use sea_orm::{DatabaseConnection, DbErr};
use uuid::Uuid;

/// One per test binary, so a borrow of it outlives any future that holds it.
pub fn live() -> &'static LiveBuildsPort {
    static LIVE: std::sync::OnceLock<LiveBuildsPort> = std::sync::OnceLock::new();
    LIVE.get_or_init(|| std::sync::Arc::new(oxy_custom_apps::env_resolve::PointerLiveBuilds))
}

/// Oxy's database with [`live`] beside it, for a function that takes both.
pub fn reads(db: &DatabaseConnection) -> CatalogReads<'_> {
    CatalogReads { db, live: live() }
}

/// `scope_mutes`, with `set!` taking Oxy's database where `set` takes
/// [`reads`] (a macro, so it is the old call at the call site).
pub mod scope_mutes {
    pub use oxy_api_notifications::scope_mutes::*;

    macro_rules! set {
        ($db:expr, $($rest:expr),+ $(,)?) => {
            oxy_api_notifications::scope_mutes::set($crate::with_live::reads($db), $($rest),+)
        };
    }
    pub(crate) use set;
}

pub mod inbox_view {
    pub use oxy_api_notifications::inbox_view::*;

    pub async fn items(
        db: &super::DatabaseConnection,
        page: Vec<entity::notifications::Model>,
    ) -> Result<Vec<InboxItem>, super::DbErr> {
        oxy_api_notifications::inbox_view::items(db, super::live(), page).await
    }
}

pub mod delivery {
    pub use oxy_api_notifications::delivery::*;
    use oxy_api_notifications::task_queue::OnQueue;
    use oxy_slack_contracts::dm::SlackDirectMessages;

    pub async fn deliver_send(
        db: &super::DatabaseConnection,
        send_id: super::Uuid,
        slack: &dyn SlackDirectMessages<super::DatabaseConnection>,
    ) -> DeliveryReport {
        oxy_api_notifications::delivery::deliver_send(db, super::live(), send_id, slack).await
    }

    pub async fn deliver_queued(
        on: OnQueue<'_>,
        send_id: super::Uuid,
        slack: &dyn SlackDirectMessages<super::DatabaseConnection>,
    ) -> DeliveryReport {
        oxy_api_notifications::delivery::deliver_queued(on, super::live(), send_id, slack).await
    }
}

pub mod send {
    use oxy_notifications::ports::DeliveryQueue;
    use oxy_notifications::send::{Outgoing, SendError, Sent};
    use oxy_slack_contracts::dm::SlackDirectMessages;

    pub async fn send(
        db: &super::DatabaseConnection,
        queue: &DeliveryQueue,
        slack: &dyn SlackDirectMessages<super::DatabaseConnection>,
        out: Outgoing,
    ) -> Result<Sent, SendError> {
        oxy_api_notifications::send::send(db, queue, super::live(), slack, out).await
    }
}

pub mod handler {
    pub use oxy_api_notifications::catalog::handler::*;

    pub async fn catalog_for(
        db: &super::DatabaseConnection,
        user: &super::AuthenticatedUser,
    ) -> Result<CatalogResponse, super::DbErr> {
        oxy_api_notifications::catalog::handler::catalog_for(db, super::live(), user).await
    }
}

pub mod document {
    pub use oxy_api_notifications::settings::document::*;

    pub async fn document_for(
        db: &super::DatabaseConnection,
        user: &super::AuthenticatedUser,
    ) -> Result<NotificationSettings, super::DbErr> {
        oxy_api_notifications::settings::document::document_for(db, super::live(), user).await
    }
}

pub mod patch {
    use oxy_api_notifications::settings::document::NotificationSettings;
    pub use oxy_api_notifications::settings::patch::*;

    pub async fn apply(
        db: &super::DatabaseConnection,
        user: &super::AuthenticatedUser,
        if_match: Option<&str>,
        body: &[u8],
    ) -> Result<NotificationSettings, PatchError> {
        oxy_api_notifications::settings::patch::apply(db, super::live(), user, if_match, body).await
    }
}

pub mod inbox {
    use axum::http::StatusCode;
    pub use oxy_api_notifications::inbox::*;
    use oxy_api_notifications::inbox_view::{InboxItem, Links};

    pub async fn page(
        db: &super::DatabaseConnection,
        user: &super::AuthenticatedUser,
        q: &InboxQuery,
        links: &Links,
    ) -> Result<InboxResponse, StatusCode> {
        oxy_api_notifications::inbox::page(db, super::live(), user, q, links).await
    }

    pub async fn item(
        db: &super::DatabaseConnection,
        user: &super::AuthenticatedUser,
        id: super::Uuid,
        links: &Links,
    ) -> Result<InboxItem, StatusCode> {
        oxy_api_notifications::inbox::item(db, super::live(), user, id, links).await
    }
}

pub mod handlers {
    use axum::http::StatusCode;
    use oxy_api_notifications::filter::FilterParams;

    pub async fn read_all(
        db: &super::DatabaseConnection,
        user: &super::AuthenticatedUser,
        filter: &FilterParams,
    ) -> Result<u64, StatusCode> {
        oxy_api_notifications::handlers::read_all(db, super::live(), user, filter).await
    }
}

pub mod actions {
    pub use oxy_api_notifications::actions::*;
    use oxy_api_notifications::inbox_view::Links;

    pub async fn plan(
        db: &super::DatabaseConnection,
        user: &super::AuthenticatedUser,
        id: super::Uuid,
        action_id: &str,
        links: &Links,
    ) -> Result<(entity::notifications::Model, Plan), Refused> {
        oxy_api_notifications::actions::plan(super::reads(db), user, id, action_id, links).await
    }
}
