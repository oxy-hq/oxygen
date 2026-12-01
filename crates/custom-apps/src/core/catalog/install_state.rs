//! A catalog install's store state (`internal-docs/catalog-apps.md` §2.6):
//! whether its store holds the catalog app's production files.
//!
//! - `needs_store`: the org has no store for the app yet. An operator
//!   provisions it; nothing here does.
//! - `ready`: the store holds every file production declares.
//! - `failed`: the last apply failed. The install keeps serving
//!   `pinned_build_id`, the last build whose files it holds, until an apply
//!   succeeds.
//!
//! No row reads as an install that predates the table: it serves the catalog
//! app's production, unpinned.

use std::collections::HashMap;

use entity::{apps, catalog_install_state};
use sea_orm::sea_query::OnConflict;
use sea_orm::{
    ColumnTrait, ConnectionTrait, DatabaseConnection, DbErr, EntityTrait, QueryFilter, Set,
};
use uuid::Uuid;

/// Where an install's store stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoreState {
    NeedsStore,
    Ready,
    Failed,
}

impl StoreState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NeedsStore => "needs_store",
            Self::Ready => "ready",
            Self::Failed => "failed",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "needs_store" => Some(Self::NeedsStore),
            "ready" => Some(Self::Ready),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }
}

/// The state row of `install_id`, if one was recorded.
pub async fn state_of<C: ConnectionTrait>(
    db: &C,
    install_id: Uuid,
) -> Result<Option<catalog_install_state::Model>, DbErr> {
    catalog_install_state::Entity::find_by_id(install_id)
        .one(db)
        .await
}

/// The state rows of `install_ids`, keyed by install, in one query.
pub async fn states_of<C: ConnectionTrait>(
    db: &C,
    install_ids: &[Uuid],
) -> Result<HashMap<Uuid, catalog_install_state::Model>, DbErr> {
    if install_ids.is_empty() {
        return Ok(HashMap::new());
    }
    Ok(catalog_install_state::Entity::find()
        .filter(catalog_install_state::Column::InstallId.is_in(install_ids.iter().copied()))
        .all(db)
        .await?
        .into_iter()
        .map(|row| (row.install_id, row))
        .collect())
}

/// Record `install`'s state, replacing any before it. `pinned` is the build
/// it serves meanwhile (`None` serves the catalog app's production);
/// `error` is what the operator reads. Nothing for a row that is not an
/// install.
pub async fn record<C: ConnectionTrait>(
    db: &C,
    install: &apps::Model,
    state: StoreState,
    pinned: Option<Uuid>,
    error: Option<String>,
) -> Result<(), DbErr> {
    let Ok(crate::source::AppSource::Catalog { catalog_app_id }) =
        crate::source::AppSource::from_model(install)
    else {
        return Ok(());
    };
    let row = catalog_install_state::ActiveModel {
        install_id: Set(install.id),
        catalog_app_id: Set(catalog_app_id),
        org_id: Set(install.org_id),
        store: Set(state.as_str().to_string()),
        pinned_build_id: Set(pinned),
        last_error: Set(error),
        updated_at: Set(chrono::Utc::now().fixed_offset()),
    };
    catalog_install_state::Entity::insert(row)
        .on_conflict(
            OnConflict::column(catalog_install_state::Column::InstallId)
                .update_columns([
                    catalog_install_state::Column::Store,
                    catalog_install_state::Column::PinnedBuildId,
                    catalog_install_state::Column::LastError,
                    catalog_install_state::Column::UpdatedAt,
                ])
                .to_owned(),
        )
        .exec(db)
        .await?;
    // The pin rides the install's cached resolution.
    crate::cache::invalidate_app_resolution_cache_for_app(install.id);
    Ok(())
}

/// Whether `install`'s org has the store its catalog app's writer names. A
/// read that fails counts as having one, so the failure is shown, not hidden
/// as a store still to provision.
pub async fn has_store(
    db: &DatabaseConnection,
    install: &apps::Model,
    catalog_app_id: Uuid,
) -> bool {
    let Ok(writer) = oxy_oltp::schema::WriterRef::app(
        oxy_oltp::catalog_writer::catalog_writer_name(catalog_app_id),
    ) else {
        return true;
    };
    oxy_oltp::resolver::writer_is_provisioned(db, install.org_id, &writer)
        .await
        .unwrap_or(true)
}

#[cfg(test)]
mod tests {
    use super::StoreState;

    #[test]
    fn a_state_reads_back_as_itself() {
        for state in [
            StoreState::NeedsStore,
            StoreState::Ready,
            StoreState::Failed,
        ] {
            assert_eq!(StoreState::parse(state.as_str()), Some(state));
        }
        assert_eq!(StoreState::parse("provisioning"), None);
    }
}
