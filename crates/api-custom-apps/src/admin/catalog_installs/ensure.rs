//! One install of a catalog app in an org.

use chrono::Utc;
use entity::{apps, organizations, workspaces};
use oxy_custom_apps::publisher::OltpInstalls;
use oxy_custom_apps::source::{CATALOG_SOURCE_TYPE, SourceSpec};
use sea_orm::sea_query::Expr;
use sea_orm::{
    ActiveModelTrait, ActiveValue, ColumnTrait, DatabaseConnection, DbErr, EntityTrait,
    QueryFilter, QueryOrder,
};
use uuid::Uuid;

/// What [`ensure_install`] found or made.
#[derive(Debug, Clone, PartialEq)]
pub enum Ensured {
    /// A new install, published to the org's members.
    Created(apps::Model),
    /// The org already has one, under whatever slug.
    Existing(apps::Model),
    /// The org has no workspace to put it in yet.
    NoWorkspace,
    /// The org's own apps hold both slugs an install may take.
    SlugTaken,
}

/// Make sure `org_id` has an install of `catalog`: in the org's workspace (its
/// oldest), under the catalog app's slug or else `<slug>-app`, published and
/// open to every member, its store brought to production when the org has
/// one ([`super::refresh_store`]).
///
/// Idempotent: an org with an install of the app, made by hand under another
/// slug included, keeps it. Two callers racing for one org make one row; the
/// loser reads it as [`Ensured::Existing`].
pub async fn ensure_install(
    (db, oltp): (&DatabaseConnection, &dyn OltpInstalls),
    catalog: &apps::Model,
    org_id: Uuid,
) -> Result<Ensured, DbErr> {
    if let Some(existing) = install_in_org(db, catalog.id, org_id).await? {
        return Ok(Ensured::Existing(existing));
    }
    let Some(workspace) = org_workspace(db, org_id).await? else {
        return Ok(Ensured::NoWorkspace);
    };
    let Some(org) = organizations::Entity::find_by_id(org_id).one(db).await? else {
        return Ok(Ensured::NoWorkspace);
    };
    for slug in [catalog.slug.clone(), format!("{}-app", catalog.slug)] {
        if slug_taken(db, org_id, &slug).await? {
            // A racing caller may have just taken it with this app's install.
            if let Some(existing) = install_in_org(db, catalog.id, org_id).await? {
                return Ok(Ensured::Existing(existing));
            }
            continue;
        }
        match insert_install(db, catalog, &org, workspace, &slug).await {
            Ok(row) => {
                oxy_custom_apps::cache::invalidate_app_resolution_cache();
                super::refresh_store((db, oltp), &row).await?;
                return Ok(Ensured::Created(row));
            }
            Err(e) if oxy_platform::db::is_unique_violation(&e) => {
                if let Some(existing) = install_in_org(db, catalog.id, org_id).await? {
                    return Ok(Ensured::Existing(existing));
                }
            }
            Err(e) => return Err(e),
        }
    }
    Ok(Ensured::SlugTaken)
}

/// The org's install of `catalog_app_id`, oldest first, if it has one.
pub(crate) async fn install_in_org(
    db: &DatabaseConnection,
    catalog_app_id: Uuid,
    org_id: Uuid,
) -> Result<Option<apps::Model>, DbErr> {
    apps::Entity::find()
        .filter(apps::Column::OrgId.eq(org_id))
        .filter(apps::Column::SourceType.eq(CATALOG_SOURCE_TYPE))
        .filter(Expr::cust_with_values(
            "source_config->>'catalog_app_id' = $1",
            [catalog_app_id.to_string()],
        ))
        .order_by_asc(apps::Column::CreatedAt)
        .one(db)
        .await
}

/// The org's oldest workspace: the one-per-org rule's, or the one an older org
/// was created with.
pub(crate) async fn org_workspace(
    db: &DatabaseConnection,
    org_id: Uuid,
) -> Result<Option<Uuid>, DbErr> {
    Ok(workspaces::Entity::find()
        .filter(workspaces::Column::OrgId.eq(org_id))
        .order_by_asc(workspaces::Column::CreatedAt)
        .one(db)
        .await?
        .map(|ws| ws.id))
}

async fn slug_taken(db: &DatabaseConnection, org_id: Uuid, slug: &str) -> Result<bool, DbErr> {
    Ok(apps::Entity::find()
        .filter(apps::Column::OrgId.eq(org_id))
        .filter(apps::Column::Slug.eq(slug))
        .one(db)
        .await?
        .is_some())
}

/// The install row, as the console's create writes one, but published at once.
async fn insert_install(
    db: &DatabaseConnection,
    catalog: &apps::Model,
    org: &organizations::Model,
    workspace: Uuid,
    slug: &str,
) -> Result<apps::Model, DbErr> {
    let now = Utc::now().fixed_offset();
    let (source_type, source_config) = SourceSpec::Catalog {
        catalog_app_id: catalog.id,
    }
    .into_columns();
    apps::ActiveModel {
        id: ActiveValue::Set(Uuid::new_v4()),
        slug: ActiveValue::Set(slug.to_string()),
        name: ActiveValue::Set(catalog.name.clone()),
        org_id: ActiveValue::Set(org.id),
        project_id: ActiveValue::Set(workspace),
        branch: ActiveValue::Set("main".to_string()),
        source_repo: ActiveValue::Set(catalog.source_repo.clone()),
        status: ActiveValue::Set("created".to_string()),
        source_type: ActiveValue::Set(source_type),
        source_config: ActiveValue::Set(source_config),
        published_at: ActiveValue::Set(Some(now)),
        repo_path: ActiveValue::Set(Some(format!("{}/{slug}", org.slug))),
        created_at: ActiveValue::Set(now),
        updated_at: ActiveValue::Set(now),
        ..Default::default()
    }
    .insert(db)
    .await
}
