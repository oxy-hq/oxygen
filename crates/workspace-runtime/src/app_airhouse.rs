//! The Airhouse connection a custom app writes its own facts through.
//!
//! Minted for the app (`BrokerSubject::App`), never for whoever invoked the
//! function, so a schedule, a webhook and a click write the same way. Pooled
//! per app like every other Airhouse identity, and on the serving endpoint
//! rather than the analytics pool, because these are writes.

use std::sync::Arc;

use agentic_connector::DatabaseConnector;
use oxy_shared::errors::OxyError;
use uuid::Uuid;

use crate::airhouse_pool::ceiling::PoolCeiling;

/// Connect as `app_slug`, asking Airhouse to confine writes to `schema`.
///
/// An Airhouse that predates scoped credentials returns a tenant-wide Writer.
/// That is logged, not refused: the host checks every statement against the
/// schema before it is sent (`airhouse::sql_rules`), so the scope is a second
/// fence, not the only one.
///
/// Pooled per **schema** as well as per app: a staging run writes the app's
/// sibling (`app_<writer>__staging`) on a credential scoped to it, and sharing
/// one pooled connection would hand staging production's scope — or
/// production a credential confined to staging's schema.
pub async fn connector(
    workspace_id: Uuid,
    app_slug: &str,
    schema: &str,
    ceiling: PoolCeiling,
) -> Result<Arc<dyn DatabaseConnector>, OxyError> {
    let key = pool_key(workspace_id, app_slug, schema);
    connect(
        key,
        workspace_id,
        (app_slug, schema),
        airhouse::UserRole::Writer,
        ceiling,
    )
    .await
}

/// Connect as `app_slug` with a Reader: unscoped, because a Reader writes
/// nothing to confine. `ctx.airhouse.query` takes it under the `snapshot`
/// mode, whose time-travel reads (`AT (TIMESTAMP => …)`) Airhouse refuses on
/// a schema-scoped Writer — it checks a scoped credential's SQL with a parser
/// that has no table versioning. `schema` names the app's audit subject only.
pub async fn reader(
    workspace_id: Uuid,
    app_slug: &str,
    schema: &str,
    ceiling: PoolCeiling,
) -> Result<Arc<dyn DatabaseConnector>, OxyError> {
    let key = format!("{}:reader", pool_key(workspace_id, app_slug, schema));
    connect(
        key,
        workspace_id,
        (app_slug, schema),
        airhouse::UserRole::Reader,
        ceiling,
    )
    .await
}

/// `app` is the app's slug and the schema its credential is scoped to.
async fn connect(
    key: String,
    workspace_id: Uuid,
    (app_slug, schema): (&str, &str),
    role: airhouse::UserRole,
    ceiling: PoolCeiling,
) -> Result<Arc<dyn DatabaseConnector>, OxyError> {
    let (slug, schema) = (app_slug.to_string(), schema.to_string());
    let pool_key = key.clone();
    super::airhouse_pool::get_or_build(key, || async move {
        let endpoint = airhouse::wire_endpoint().ok_or_else(|| {
            OxyError::ConfigurationError(
                "ctx.airhouse: AIRHOUSE_WIRE_HOST is not configured; the airhouse integration \
                 must be enabled"
                    .into(),
            )
        })?;
        let broker = airhouse::token_broker().ok_or_else(|| {
            OxyError::ConfigurationError(
                "ctx.airhouse: the Airhouse token broker is not initialised".into(),
            )
        })?;
        let cred = broker
            .mint_for_app(
                workspace_id,
                &slug,
                &schema,
                role,
                airhouse::DEFAULT_INTERNAL_TTL,
            )
            .await
            .map_err(OxyError::from)?;
        if role == airhouse::UserRole::Writer && cred.write_schemas.is_none() {
            tracing::warn!(
                %workspace_id,
                app = %slug,
                %schema,
                "Airhouse returned an unscoped Writer for this app (it predates write_schemas); \
                 its writes are confined by the host's statement check alone"
            );
        }
        // Against the process-wide airhouse connection budget, retrying while
        // the data plane answers `53300` — `ctx.airhouse` draws on the same
        // upstream connection slots as the analytics path, so it has to share
        // the ceiling rather than have one of its own.
        let conn =
            super::airhouse_pool::ceiling::connect_within_budget(&pool_key, ceiling, || async {
                agentic_connector::AirhouseConnector::new(
                    &endpoint.host,
                    endpoint.port,
                    &cred.username,
                    &cred.password,
                    &cred.tenant,
                )
                .await
                .map_err(|e| {
                    OxyError::DBError(format!(
                        "ctx.airhouse could not connect to {}:{}: {e}",
                        endpoint.host, endpoint.port
                    ))
                })
            })
            .await?;
        // Retire the connection before airhouse stops accepting this app
        // credential, rather than discovering the close mid-request.
        let conn = conn.credential_expires_at(cred.expires_at.timestamp().max(0) as u64);
        Ok(Arc::new(conn))
    })
    .await
}

/// The pool entry an app's connection to `schema` lives under. Starts with the
/// pool's app prefix, so it counts against the app identity budget.
fn pool_key(workspace_id: Uuid, app_slug: &str, schema: &str) -> String {
    format!("app:{workspace_id}:{app_slug}:{schema}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn production_and_its_sibling_are_two_pooled_connections() {
        let ws = Uuid::nil();
        let production = pool_key(ws, "store-ops", "app_store_ops");
        let staging = pool_key(ws, "store-ops", "app_store_ops__staging");
        assert_ne!(production, staging);
        assert!(production.starts_with("app:") && staging.starts_with("app:"));
    }

    #[test]
    fn the_reader_is_pooled_apart_from_the_writer() {
        let ws = Uuid::nil();
        let writer = pool_key(ws, "store-ops", "app_store_ops");
        let reader = format!("{writer}:reader");
        assert_ne!(writer, reader);
        assert!(reader.starts_with("app:"));
    }
}
