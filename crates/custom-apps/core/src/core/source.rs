//! `AppSource` — facade over the runtime source for a custom app.
//!
//! Each registered app has a `source_type` column with a `source_config`
//! payload. At request time the bundle-serve handler parses the model into an
//! [`AppSource`] and dispatches on it.
//!
//! There are two sources:
//!
//! - [`AppSource::S3`], the build-store pipeline. The store itself picks S3 or
//!   the filesystem from `OXY_CUSTOMER_APPS_S3_BUCKET`, so "s3" names the
//!   pipeline, not the bucket.
//! - [`AppSource::Catalog`], an install of a catalog app
//!   (`internal-docs/catalog-apps.md`): the row has no builds of its own and
//!   serves the builds of the app it names, an `s3` app its publisher listed
//!   in `catalog_apps`. Nobody publishes to an install.
//!
//! ## Removed sources (2026-09-17)
//!
//! Two more used to exist, and neither had users:
//!
//! - **`v0`** reverse-proxied an app hosted elsewhere (v0.dev, Vercel) through
//!   oxy, in a module of its own that had to strip cookies, rewrite forwarding
//!   headers and police `Set-Cookie` coming back — a security boundary kept
//!   for nobody.
//! - **`local`** served a directory on the oxy host straight off disk, which
//!   bypassed builds and channels entirely and so never exercised the real
//!   serving path (the seed already avoided it for that reason). Linking one
//!   also needed a filesystem browser in the admin API.
//!
//! A row still carrying either type is not migrated: [`AppSource::from_model`]
//! reports it as an unknown type, serving answers `500` for that one app and
//! records it, and the fleet health view shows it as down. Nothing else about
//! the registry depends on the type parsing.
//!
//! The facade stays so that adding a source again is contained: extend the enum,
//! `from_model`, `SourceSpec`, and the serve dispatch.

use entity::apps;
use serde::{Deserialize, Serialize};

use uuid::Uuid;

/// The `source_type` of a catalog app install.
pub const CATALOG_SOURCE_TYPE: &str = "catalog";

/// The runtime sources oxy knows how to render.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppSource {
    /// Bundle served from the build store — the published or draft build the
    /// app's channel points at.
    S3,
    /// An install of the catalog app `catalog_app_id`: served from that app's
    /// builds, under this row's identity (org, workspace, slug, access).
    Catalog { catalog_app_id: Uuid },
}

/// Wire representation of `source_config` per variant. Kept as a tagged
/// union so the API contract is explicit on both ends, and so a create request
/// naming a removed source fails to deserialize rather than being stored.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum SourceSpec {
    S3,
    /// An install of a catalog app. Only `create_app` accepts it, and only for
    /// an app listed in `catalog_apps` (`crate::catalog`).
    Catalog {
        catalog_app_id: Uuid,
    },
}

/// The `source_config` of an install, as stored.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct CatalogConfig {
    catalog_app_id: Uuid,
}

impl SourceSpec {
    /// Serialise to the `(source_type, source_config)` column pair stored on
    /// the `apps` table.
    pub fn into_columns(self) -> (String, serde_json::Value) {
        match self {
            SourceSpec::S3 => ("s3".to_string(), serde_json::json!({})),
            SourceSpec::Catalog { catalog_app_id } => (
                CATALOG_SOURCE_TYPE.to_string(),
                serde_json::json!({ "catalog_app_id": catalog_app_id }),
            ),
        }
    }
}

#[derive(Debug)]
pub enum ParseError {
    /// `source_type` is not one of the known variants — including the removed
    /// `v0` and `local`.
    UnknownType(String),
    /// `source_type` is known, `source_config` does not fit it.
    BadConfig { source_type: String, reason: String },
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ParseError::UnknownType(t) => write!(f, "unknown source_type {t:?}"),
            ParseError::BadConfig {
                source_type,
                reason,
            } => write!(
                f,
                "bad source_config for source_type {source_type:?}: {reason}"
            ),
        }
    }
}

impl std::error::Error for ParseError {}

impl AppSource {
    /// Read `source_type` from an `apps` row and produce a typed variant.
    /// Existing rows from before the source column land with
    /// `source_type = "s3"`, so they round-trip cleanly to [`AppSource::S3`].
    pub fn from_model(app: &apps::Model) -> Result<Self, ParseError> {
        match app.source_type.as_str() {
            "s3" => Ok(AppSource::S3),
            CATALOG_SOURCE_TYPE => {
                let config: CatalogConfig = serde_json::from_value(app.source_config.clone())
                    .map_err(|e| ParseError::BadConfig {
                        source_type: CATALOG_SOURCE_TYPE.to_string(),
                        reason: e.to_string(),
                    })?;
                if config.catalog_app_id == app.id {
                    return Err(ParseError::BadConfig {
                        source_type: CATALOG_SOURCE_TYPE.to_string(),
                        reason: "an install cannot name itself".to_string(),
                    });
                }
                Ok(AppSource::Catalog {
                    catalog_app_id: config.catalog_app_id,
                })
            }
            other => Err(ParseError::UnknownType(other.to_string())),
        }
    }

    /// The app whose builds this row serves: its own id, or for an install the
    /// catalog app's. Builds, their objects and the environment pointers are
    /// all keyed by this id.
    pub fn builds_from(&self, app_id: Uuid) -> Uuid {
        match self {
            AppSource::S3 => app_id,
            AppSource::Catalog { catalog_app_id } => *catalog_app_id,
        }
    }
}

/// Whether `app` is a catalog app install — by its `source_type` alone, so a
/// row whose config fails to parse still counts as one, and is refused as one
/// (never published to, never running functions).
pub fn is_catalog_install(app: &apps::Model) -> bool {
    app.source_type == CATALOG_SOURCE_TYPE
}

#[cfg(test)]
mod tests {
    use super::*;
    use entity::apps;
    use serde_json::json;

    fn fake_app(source_type: &str, source_config: serde_json::Value) -> apps::Model {
        apps::Model {
            visibility: "org".to_string(),
            id: uuid::Uuid::nil(),
            slug: "x".to_string(),
            name: "X".to_string(),
            org_id: uuid::Uuid::nil(),
            project_id: uuid::Uuid::nil(),
            branch: "main".to_string(),
            source_repo: "oxy-hq/customer-apps".to_string(),
            status: "created".to_string(),
            source_type: source_type.to_string(),
            source_config,
            bootstrap_pr_url: None,
            last_synced_at: None,
            manifest_override: None,
            published_at: None,
            repo_path: None,
            last_promoted_by: None,
            last_promoted_at: None,
            require_second_person_to_promote: false,
            promotion_checks: None,
            llm_paused: false,
            functions_paused: false,
            function_pauses: serde_json::json!({}),
            created_at: chrono::Utc::now().fixed_offset(),
            updated_at: chrono::Utc::now().fixed_offset(),
        }
    }

    #[test]
    fn from_model_s3_ignores_config() {
        let app = fake_app("s3", json!({}));
        assert_eq!(AppSource::from_model(&app).unwrap(), AppSource::S3);
    }

    /// A row left over from before the removal must not be served as if it were
    /// something else. It fails to parse, which serving turns into a recorded
    /// 500 for that one app — visible in fleet health, not silent.
    #[test]
    fn a_removed_source_type_is_unknown_not_reinterpreted() {
        for removed in ["v0", "local"] {
            let app = fake_app(removed, json!({ "url": "https://x", "path": "/p" }));
            let err = AppSource::from_model(&app).unwrap_err();
            assert!(
                matches!(&err, ParseError::UnknownType(t) if t == removed),
                "{removed}: {err}"
            );
        }
    }

    #[test]
    fn from_model_unknown_type_errors() {
        let app = fake_app("vercel", json!({}));
        let err = AppSource::from_model(&app).unwrap_err();
        assert!(matches!(err, ParseError::UnknownType(t) if t == "vercel"));
    }

    /// The create API deserializes a `SourceSpec`, so this is what turns a
    /// request for a removed source into a 4xx instead of a stored row.
    #[test]
    fn a_create_request_for_a_removed_source_does_not_deserialize() {
        for body in [
            json!({ "type": "v0", "url": "https://v0.dev/x" }),
            json!({ "type": "local", "path": "/p" }),
        ] {
            assert!(
                serde_json::from_value::<SourceSpec>(body.clone()).is_err(),
                "{body}"
            );
        }
        assert_eq!(
            serde_json::from_value::<SourceSpec>(json!({ "type": "s3" })).unwrap(),
            SourceSpec::S3
        );
    }

    #[test]
    fn an_install_names_the_app_whose_builds_it_serves() {
        let catalog = uuid::Uuid::new_v4();
        let (ty, cfg) = SourceSpec::Catalog {
            catalog_app_id: catalog,
        }
        .into_columns();
        let mut app = fake_app(&ty, cfg);
        app.id = uuid::Uuid::new_v4();
        let source = AppSource::from_model(&app).unwrap();
        assert_eq!(
            source,
            AppSource::Catalog {
                catalog_app_id: catalog
            }
        );
        assert_eq!(source.builds_from(app.id), catalog);
        assert!(is_catalog_install(&app));
        assert_eq!(AppSource::S3.builds_from(app.id), app.id);
    }

    /// A broken config is refused, not served as the row's own (empty) builds:
    /// serving turns the error into a recorded 500 for that one app.
    #[test]
    fn an_install_with_a_bad_config_does_not_parse() {
        for cfg in [json!({}), json!({ "catalog_app_id": "not-a-uuid" })] {
            let app = fake_app("catalog", cfg.clone());
            assert!(
                matches!(
                    AppSource::from_model(&app),
                    Err(ParseError::BadConfig { .. })
                ),
                "{cfg}"
            );
            // Still an install for every refusal that asks.
            assert!(is_catalog_install(&app));
        }
    }

    #[test]
    fn an_install_cannot_name_itself() {
        let mut app = fake_app("catalog", json!({}));
        app.id = uuid::Uuid::new_v4();
        app.source_config = json!({ "catalog_app_id": app.id });
        assert!(matches!(
            AppSource::from_model(&app),
            Err(ParseError::BadConfig { .. })
        ));
    }

    #[test]
    fn a_catalog_create_request_deserializes() {
        let id = uuid::Uuid::new_v4();
        assert_eq!(
            serde_json::from_value::<SourceSpec>(
                json!({ "type": "catalog", "catalog_app_id": id })
            )
            .unwrap(),
            SourceSpec::Catalog { catalog_app_id: id }
        );
        assert!(serde_json::from_value::<SourceSpec>(json!({ "type": "catalog" })).is_err());
    }

    #[test]
    fn source_spec_into_columns() {
        let (ty, cfg) = SourceSpec::S3.into_columns();
        assert_eq!(ty, "s3");
        assert!(cfg.is_object());
    }
}
