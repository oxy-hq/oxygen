//! Who a delivery is for: the app and environment its address or its caller
//! names, the function that takes its mail, and whether its sender is a member
//! of the app's org.

use entity::{app_builds, app_functions, apps, org_members, organizations, users};
use oxy_custom_apps::env_resolve::resolve_function_environment;
use oxy_custom_apps::manifest::retention_policy_from_build_manifest;
use oxy_custom_apps::storage::RetentionPolicy;
use oxy_custom_apps_runtime::function_trigger::MailContract;
use oxy_custom_apps_runtime::mail_intake::{MailError, MailTarget, address_of};
use oxy_shared::hosts::mail_address::parse_mail_address;
use oxy_surface_core::custom_app_environment::AppEnvironment;
use sea_orm::sea_query::{Expr, ExprTrait, Func};
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter};

use crate::custom_apps_functions::function_mail_contract;
use crate::webhooks::app_function::resolve_app;
use crate::webhooks::app_function_env::is_open;

/// The domain mail is received on, from the deployment's hosts
/// (`OXY_MAIL_IN_DOMAIN`); `None` means no app has an address.
fn mail_in_domain() -> Option<String> {
    oxy_host_dispatch::hosts::current().mail_in_domain.clone()
}

/// An app environment a delivery is for.
#[derive(Debug, Clone)]
pub(super) struct Resolved {
    pub app: apps::Model,
    pub environment: AppEnvironment,
}

fn db_err(what: &str, e: impl std::fmt::Display) -> MailError {
    MailError::Failed(format!("{what}: {e}"))
}

/// The app environment `target` names, when it exists and takes mail:
/// `None` for an unknown address, app or environment, and a sandbox that is
/// gone or past its idle expiry.
pub(super) async fn resolve(
    db: &DatabaseConnection,
    target: &MailTarget,
) -> Result<Option<Resolved>, MailError> {
    let (app, environment) = match target {
        MailTarget::Address(address) => {
            let Some(domain) = mail_in_domain() else {
                return Ok(None);
            };
            let Some((environment, org_slug, app_slug)) = parse_mail_address(address, &domain)
            else {
                return Ok(None);
            };
            (resolve_app(db, &org_slug, &app_slug).await, environment)
        }
        MailTarget::Environment {
            app_id,
            environment,
        } => {
            let app = apps::Entity::find_by_id(*app_id)
                .one(db)
                .await
                .map_err(|e| db_err("app lookup", e))?;
            (app, environment.clone())
        }
    };
    let Some(app) = app else { return Ok(None) };
    if !is_open(db, &app, &environment).await {
        return Ok(None);
    }
    Ok(Some(Resolved { app, environment }))
}

/// The address this environment receives mail at, or the empty string when
/// none is configured: what a message's `to` says.
pub(super) async fn address_for(
    db: &DatabaseConnection,
    target: &Resolved,
) -> Result<String, MailError> {
    let org = organizations::Entity::find_by_id(target.app.org_id)
        .one(db)
        .await
        .map_err(|e| db_err("org lookup", e))?;
    let domain = mail_in_domain();
    Ok(org
        .zip(domain)
        .and_then(|(org, domain)| {
            address_of(&domain, &target.environment, &org.slug, &target.app.slug)
        })
        .unwrap_or_default())
}

/// The function that takes an environment's mail.
pub(super) struct MailFunction {
    pub name: String,
    pub contract: MailContract,
    /// The build's `storage.retention`, which what is delivered follows as
    /// anything the app writes does.
    pub retention: RetentionPolicy,
}

/// The function of the build `target`'s environment serves that declares
/// `mail`. `None` when the environment serves no build or
/// none of its functions takes mail.
pub(super) async fn mail_function(
    db: &DatabaseConnection,
    target: &Resolved,
) -> Result<Option<MailFunction>, MailError> {
    let resolved = resolve_function_environment(db, &target.app, &target.environment)
        .await
        .map_err(|e| db_err("environment lookup", e))?;
    let Some(build_id) = resolved.build_id else {
        return Ok(None);
    };
    let functions = app_functions::Entity::find()
        .filter(app_functions::Column::BuildId.eq(build_id))
        .all(db)
        .await
        .map_err(|e| db_err("function lookup", e))?;
    let found = functions.into_iter().find_map(|f| {
        let contract = function_mail_contract(f.manifest_json.as_ref()?)?;
        Some((f.name, contract))
    });
    let Some((name, contract)) = found else {
        return Ok(None);
    };
    let manifest = app_builds::Entity::find_by_id(build_id)
        .one(db)
        .await
        .map_err(|e| db_err("build lookup", e))?
        .and_then(|build| build.manifest_json);
    Ok(Some(MailFunction {
        name,
        contract,
        retention: retention_policy_from_build_manifest(manifest.as_ref(), target.app.id),
    }))
}

/// Whether `from` (lower-case) is the email of a member of `org_id`.
pub(super) async fn sender_is_member(
    db: &DatabaseConnection,
    org_id: uuid::Uuid,
    from: &str,
) -> Result<bool, MailError> {
    let user_ids: Vec<uuid::Uuid> = users::Entity::find()
        .filter(Expr::expr(Func::lower(Expr::col(users::Column::Email))).eq(from))
        .all(db)
        .await
        .map_err(|e| db_err("sender lookup", e))?
        .into_iter()
        .map(|u| u.id)
        .collect();
    if user_ids.is_empty() {
        return Ok(false);
    }
    let member = org_members::Entity::find()
        .filter(org_members::Column::OrgId.eq(org_id))
        .filter(org_members::Column::UserId.is_in(user_ids))
        .one(db)
        .await
        .map_err(|e| db_err("membership lookup", e))?;
    Ok(member.is_some())
}

/// `ctx.mail` for a run in `environment` of `app`: `None` while no mail domain
/// is configured (the common case, which costs no query), or the address would
/// not fit a label, or the org cannot be read.
pub(crate) async fn ctx_mail(
    db: &DatabaseConnection,
    app: &apps::Model,
    environment: &AppEnvironment,
) -> Option<oxy_custom_apps_runtime::function_ctx::CtxMail> {
    let domain = mail_in_domain()?;
    let org = organizations::Entity::find_by_id(app.org_id)
        .one(db)
        .await
        .ok()??;
    address_of(&domain, environment, &org.slug, &app.slug)
        .map(|address| oxy_custom_apps_runtime::function_ctx::CtxMail { address })
}
