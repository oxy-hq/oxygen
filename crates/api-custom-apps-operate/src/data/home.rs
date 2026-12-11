//! Which OLTP store an environment's data is in — decided exactly as a
//! function run's `ctx.oltp` home is, and connected through the same resolver
//! the host uses, both through [`AppDataStores`], the port the function host's
//! side implements in `oxy-server` (`OltpAppDataStores`, over
//! `oltp_connection::admitted_home` and `host::writer_connection`; custom-apps split
//! C8-prep). So the browser reads what the app's own code in that environment
//! would read, and nothing else:
//!
//! - **production** — the app's writer schema on the org's database;
//! - **staging** — the app's writer schema on the org's staging branch;
//! - **a sandbox** — its own schema on the staging branch, or its own
//!   branch, as its planes say.
//!
//! The schema is derived from the app's slug (`app_writer_name`), never from
//! a request. Where an environment has no store of its own the answer is
//! [`Store::Absent`] with the reason, not production's data under another
//! name: a staging run with no staging branch reads production read-only,
//! and showing production's rows labelled "staging" would mislead.

use entity::apps;
use oxy_oltp::resolver::{ResolveError, WriterConnection, resolve_writer_connection_for_org};
use oxy_oltp::schema::{WriterRef, app_writer_name};
use oxy_surface_core::custom_app_environment::AppEnvironment;
use sea_orm::DatabaseConnection;
use serde::Serialize;

use super::super::environment_scope::ScopeError;
use oxy_custom_apps_runtime::env_policy::OltpHome;
use uuid::Uuid;

/// Where the console's app-data browser finds an environment's OLTP store:
/// the function host's own two answers, so the browser cannot drift from what
/// a function run reads. A driven port this console owns; its one
/// implementation is `oxy-server`'s `OltpAppDataStores`, over the function
/// host's `oltp_connection` (custom-apps split C8-prep). Required on
/// `CustomAppsState`.
#[async_trait::async_trait]
pub trait AppDataStores: Send + Sync {
    /// The `ctx.oltp` home a function run in `environment` of `app` is
    /// admitted to (the function gate's planes, then its OLTP home), or the
    /// refusal's message when the environment's planes cannot be read.
    async fn oltp_home(
        &self,
        db: &DatabaseConnection,
        app: &apps::Model,
        environment: &AppEnvironment,
    ) -> Result<Result<OltpHome, String>, HomeReadError>;

    /// The connection `ctx.oltp` opens as the app writer `writer` in
    /// `org_id`, on `home`.
    async fn writer_connection(
        &self,
        db: &DatabaseConnection,
        org_id: Uuid,
        writer: &str,
        home: &OltpHome,
    ) -> Result<WriterConnection, String>;
}

/// Why [`AppDataStores::oltp_home`] has no answer: a read that failed, by the
/// step it failed in.
#[derive(Debug)]
pub enum HomeReadError {
    /// Reading the environment's planes.
    Planes(sea_orm::DbErr),
    /// Deciding where its `ctx.oltp` lands.
    Home(sea_orm::DbErr),
}

/// Where an environment's data is.
#[derive(Debug)]
pub enum Store {
    /// A connection as the app's writer, its `schema` the app's (or the
    /// sandbox's) own.
    Ready(WriterConnection),
    Absent(Absent),
}

/// Why an environment has nothing to browse.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Absent {
    pub code: &'static str,
    pub reason: String,
}

fn absent(code: &'static str, reason: impl Into<String>) -> Store {
    Store::Absent(Absent {
        code,
        reason: reason.into(),
    })
}

/// The store `environment` of `app` reads and writes, through `stores`, as the
/// function gate decides and connects it.
pub async fn store_for(
    (db, stores): (&DatabaseConnection, &dyn AppDataStores),
    app: &apps::Model,
    environment: &AppEnvironment,
) -> Result<Store, ScopeError> {
    let Some(writer) = app_writer_name(&app.slug) else {
        return Ok(absent(
            "no_schema_name",
            format!("the slug {:?} cannot name an OLTP schema", app.slug),
        ));
    };
    if *environment == AppEnvironment::Production {
        return production(db, app, &writer).await;
    }
    let home = match home_of((db, stores), app, environment).await? {
        Ok(home) => home,
        Err(refused) => return Ok(refused),
    };
    if let Some(why) = unready(&home, environment) {
        return Ok(why);
    }
    Ok(
        match stores
            .writer_connection(db, app.org_id, &writer, &home)
            .await
        {
            Ok(connection) => Store::Ready(connection),
            Err(reason) => absent("store_unavailable", reason),
        },
    )
}

/// Production's store: the app's writer on the org's database.
async fn production(
    db: &DatabaseConnection,
    app: &apps::Model,
    writer: &str,
) -> Result<Store, ScopeError> {
    let writer = WriterRef::app(writer)
        .map_err(|e| ScopeError::internal("app data: name the app's writer", e))?;
    match resolve_writer_connection_for_org(db, app.org_id, &writer).await {
        Ok(connection) => Ok(Store::Ready(connection)),
        Err(ResolveError::NotProvisioned(_)) => Ok(absent(
            "org_not_provisioned",
            "this org has no OLTP database, so no app in it has stored anything with ctx.oltp",
        )),
        Err(ResolveError::WriterNotProvisioned { .. }) => Ok(absent(
            "app_not_provisioned",
            "this app has no OLTP store in production: its schema was never provisioned, so it \
             has not stored anything with ctx.oltp",
        )),
        Err(ResolveError::NotActive(_, status)) => Ok(absent(
            "store_not_active",
            format!("the org's OLTP database is not active (status: {status})"),
        )),
        Err(e @ (ResolveError::Db(_) | ResolveError::Crypto(_))) => Err(ScopeError::internal(
            "app data: resolve production's writer",
            e,
        )),
        Err(e) => Ok(absent("store_unavailable", e.to_string())),
    }
}

/// The home a function run in `environment` would be admitted to, or the
/// absence that says why it has none.
async fn home_of(
    (db, stores): (&DatabaseConnection, &dyn AppDataStores),
    app: &apps::Model,
    environment: &AppEnvironment,
) -> Result<Result<OltpHome, Store>, ScopeError> {
    match stores.oltp_home(db, app, environment).await {
        Ok(Ok(home)) => Ok(Ok(home)),
        Ok(Err(refused)) => Ok(Err(absent("planes_unreadable", refused))),
        Err(HomeReadError::Planes(e)) => Err(ScopeError::internal("app data: read planes", e)),
        Err(HomeReadError::Home(e)) => {
            Err(ScopeError::internal("app data: decide the OLTP home", e))
        }
    }
}

/// The absence a non-production `home` stands for, if it is one.
fn unready(home: &OltpHome, environment: &AppEnvironment) -> Option<Store> {
    match home {
        OltpHome::Production => Some(absent(
            "no_branch",
            format!(
                "{environment} has no OLTP store of its own: the org has no staging branch, so \
                 its functions read production's data read-only and every write is held. Switch \
                 to production to browse that data"
            ),
        )),
        OltpHome::SandboxUnready(why) => Some(absent("sandbox_schema_unready", why.fix())),
        OltpHome::EnvironmentBranchUnready(why) => Some(absent("branch_unready", why.fix())),
        OltpHome::StagingBranch(_)
        | OltpHome::SandboxSchema(_)
        | OltpHome::EnvironmentBranch(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxy_custom_apps_runtime::env_policy::{EnvBranchUnready, SandboxUnready};

    fn code(store: Option<Store>) -> Option<&'static str> {
        match store {
            Some(Store::Absent(absent)) => Some(absent.code),
            _ => None,
        }
    }

    /// Staging with no branch runs on production read-only: that is no store
    /// of staging's own, and it says so rather than serving production's rows.
    #[test]
    fn a_non_production_environment_on_production_has_no_store_of_its_own() {
        let staging = AppEnvironment::Staging;
        assert_eq!(
            code(unready(&OltpHome::Production, &staging)),
            Some("no_branch")
        );
        let Some(Store::Absent(absent)) = unready(&OltpHome::Production, &staging) else {
            panic!("an absence");
        };
        assert!(absent.reason.contains("staging"), "{}", absent.reason);
        assert!(absent.reason.contains("production"), "{}", absent.reason);
    }

    #[test]
    fn an_unready_sandbox_says_what_puts_it_right() {
        let dev = AppEnvironment::parse("dev-ana").expect("a sandbox name");
        let schema = unready(&OltpHome::SandboxUnready(SandboxUnready::Seeding), &dev);
        let Some(Store::Absent(absent)) = schema else {
            panic!("an absence");
        };
        assert_eq!(absent.code, "sandbox_schema_unready");
        assert_eq!(absent.reason, SandboxUnready::Seeding.fix());
        let branch = OltpHome::EnvironmentBranchUnready(EnvBranchUnready::Cutting);
        assert_eq!(code(unready(&branch, &dev)), Some("branch_unready"));
    }

    #[test]
    fn a_branch_home_is_read() {
        let staging = AppEnvironment::Staging;
        let home = OltpHome::StagingBranch("br-1".into());
        assert!(unready(&home, &staging).is_none());
    }
}
