//! Decision builds: a decision's module, published on its own (`oxyc decision publish`),
//! never inside an app's bundle. A decision belongs to no app.
//!
//! A build is one artifact, the bundled module ([`DECISION_MODULE_PATH`]), stored in the
//! build store under the decision's own namespace ([`store_key`]), and one
//! `decision_builds` row recording the module's sha256 and the sha256 of the
//! `.decision.yml` it was built against. A publish points the decision's `staging` at the
//! new build; a promote moves `production` to staging's build (or a named one). A run opens
//! the build its environment serves, and refuses one built from another file than the one
//! compiled at the run's revision ([`super::locate`]).
//!
//! Who may publish and promote: the people who may publish the org's apps
//! ([`super::start::may_publish`]).

use chrono::Utc;
use entity::{decision_builds, decision_environments};
use oxy_access::Caller;
use oxy_surface_core::decision_ports::DecisionApps;
use oxy_surface_core::decision_seam::DECISION_MODULE_PATH;
use sea_orm::sea_query::OnConflict;
use sea_orm::{
    ActiveValue::Set, ColumnTrait, DatabaseConnection, DbErr, EntityTrait, QueryFilter, QueryOrder,
    QuerySelect,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::start::{StartError, may_publish, promoted_revision};

/// The largest module a build may hold.
pub const MAX_MODULE_BYTES: usize = 8 * 1024 * 1024;

/// How many builds the list answers, newest first.
pub const LIST_LIMIT: u64 = 20;

/// The build-store namespace a decision's builds are stored under: a name-based UUID of
/// the workspace and the decision, so the store (keyed by one id per owner) needs nothing
/// new and two decisions never share a prefix.
pub fn store_key(workspace_id: Uuid, decision: &str) -> Uuid {
    Uuid::new_v5(&workspace_id, format!("decision:{decision}").as_bytes())
}

/// `POST …/decisions/{name}/builds`.
#[derive(Debug, Deserialize)]
pub struct PublishBuild {
    /// The bundled module (JavaScript, ES module).
    pub module: String,
    /// Hex sha256 of the `.decision.yml` the module was built against.
    pub file_sha256: String,
    /// The commit it was built from, when known.
    #[serde(default)]
    pub commit_sha: Option<String>,
    /// The build's id; generated when absent.
    #[serde(default)]
    pub build_id: Option<String>,
}

/// `POST …/decisions/{name}/promote`.
#[derive(Debug, Default, Deserialize)]
pub struct Promote {
    /// The build to serve in production; staging's when absent.
    #[serde(default)]
    pub build_id: Option<String>,
}

/// One build, as the routes answer it.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct BuildView {
    pub build_id: String,
    pub module_sha256: String,
    pub file_sha256: String,
    pub commit_sha: Option<String>,
    pub published_by: Option<Uuid>,
    pub created_at: String,
}

impl From<decision_builds::Model> for BuildView {
    fn from(b: decision_builds::Model) -> Self {
        Self {
            build_id: b.build_id,
            module_sha256: b.module_sha256,
            file_sha256: b.file_sha256,
            commit_sha: b.commit_sha,
            published_by: b.published_by,
            created_at: b.created_at.to_rfc3339(),
        }
    }
}

/// What a publish answers.
#[derive(Debug, Serialize)]
pub struct Published {
    pub build: BuildView,
    pub environment: &'static str,
    /// Whether the build's file is the one compiled at the promoted revision. `false` is
    /// not a refusal (the file may not have compiled yet), but a run refuses the build
    /// until it is.
    pub matches_compiled: bool,
}

/// `GET …/decisions/{name}/builds`.
#[derive(Debug, Serialize)]
pub struct BuildList {
    pub production: Option<BuildView>,
    pub staging: Option<BuildView>,
    /// Newest first, at most [`LIST_LIMIT`].
    pub builds: Vec<BuildView>,
    /// The sha256 of the decision file compiled at the promoted revision; `null` when the
    /// decision is not compiled there (or was compiled before the hash was recorded).
    pub compiled_file_sha256: Option<String>,
}

fn internal(what: &'static str) -> impl Fn(DbErr) -> StartError {
    move |e| StartError::Internal(format!("{what}: {e}"))
}

fn bad(why: impl Into<String>) -> StartError {
    StartError::BadRequest(why.into())
}

fn is_hex_sha256(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// What is wrong with `b`, every problem listed; `Ok` with the module's sha256.
pub fn check(apps: &dyn DecisionApps, b: &PublishBuild) -> Result<String, String> {
    let mut problems = vec![];
    if b.module.trim().is_empty() {
        problems.push("`module` is empty".to_string());
    }
    if b.module.len() > MAX_MODULE_BYTES {
        problems.push(format!(
            "the module is {} bytes; the limit is {MAX_MODULE_BYTES}",
            b.module.len()
        ));
    }
    if !is_hex_sha256(&b.file_sha256) {
        problems.push("`file_sha256` must be the hex sha256 of the decision file".into());
    }
    if let Some(id) = &b.build_id
        && !apps.is_valid_build_id(id)
    {
        problems.push(format!(
            "build id `{id}` may hold only letters, digits, `.`, `_` and `-`"
        ));
    }
    match problems.is_empty() {
        true => Ok(hex::encode(Sha256::digest(b.module.as_bytes()))),
        false => Err(problems.join("; ")),
    }
}

/// The sha256 of decision `name`'s file compiled at the promoted revision: `Err` NotFound
/// when the decision is not compiled there, `Ok(None)` when its row predates the hash.
async fn compiled_hash(
    db: &DatabaseConnection,
    workspace_id: Uuid,
    name: &str,
) -> Result<Option<String>, StartError> {
    let not_found = || StartError::NotFound(format!("decision `{name}` not found"));
    let revision = promoted_revision(db, workspace_id)
        .await
        .map_err(internal("reading the promoted revision"))?
        .ok_or_else(|| {
            StartError::NotCompiled(
                "the workspace has no compiled revision yet; retry once its compile lands".into(),
            )
        })?;
    let row = entity::decision_definitions::Entity::find_by_id((revision, name.to_string()))
        .one(db)
        .await
        .map_err(internal("reading the decision"))?
        .ok_or_else(not_found)?;
    Ok(row.file_sha256)
}

/// The build `environment` of decision `name` serves, if any.
pub async fn serving(
    db: &DatabaseConnection,
    workspace_id: Uuid,
    name: &str,
    environment: &str,
) -> Result<Option<decision_builds::Model>, DbErr> {
    let pointer = decision_environments::Entity::find_by_id((
        workspace_id,
        name.to_string(),
        environment.to_string(),
    ))
    .one(db)
    .await?;
    let Some(pointer) = pointer else {
        return Ok(None);
    };
    decision_builds::Entity::find_by_id(pointer.build_id)
        .one(db)
        .await
}

/// Point `environment` of decision `name` at build row `build`.
async fn point(
    db: &DatabaseConnection,
    who: &Publisher<'_>,
    name: &str,
    environment: &str,
    build: Uuid,
) -> Result<(), DbErr> {
    let (workspace_id, by) = (who.workspace_id, who.user_id);
    let row = decision_environments::ActiveModel {
        workspace_id: Set(workspace_id),
        decision_name: Set(name.to_string()),
        name: Set(environment.to_string()),
        build_id: Set(build),
        updated_by: Set(by),
        updated_at: Set(Utc::now().into()),
    };
    decision_environments::Entity::insert(row)
        .on_conflict(
            OnConflict::columns([
                decision_environments::Column::WorkspaceId,
                decision_environments::Column::DecisionName,
                decision_environments::Column::Name,
            ])
            .update_columns([
                decision_environments::Column::BuildId,
                decision_environments::Column::UpdatedBy,
                decision_environments::Column::UpdatedAt,
            ])
            .to_owned(),
        )
        .exec(db)
        .await?;
    Ok(())
}

/// Record `row` before its module is written: the unique (workspace, decision, build id)
/// arbitrates two publishes of one id, so the loser never overwrites the winner's module.
async fn claim(
    db: &DatabaseConnection,
    row: &decision_builds::Model,
    name: &str,
) -> Result<(), StartError> {
    let active: decision_builds::ActiveModel = row.clone().into();
    let Err(e) = decision_builds::Entity::insert(active).exec(db).await else {
        return Ok(());
    };
    Err(match e.sql_err() {
        Some(sea_orm::SqlErr::UniqueConstraintViolation(_)) => bad(format!(
            "decision `{name}` already has a build `{}`; publish under another id",
            row.build_id
        )),
        _ => internal("recording the build")(e),
    })
}

/// Who is publishing or promoting, and where.
pub struct Publisher<'a> {
    /// The custom-app domain's answers: who may publish, the build store.
    pub apps: &'a dyn DecisionApps,
    pub caller: &'a Caller,
    pub user_id: Option<Uuid>,
    pub org_id: Uuid,
    pub workspace_id: Uuid,
}

/// Store `b` as a new build of decision `name` and point its staging at it. Not found for
/// a caller who may not publish, as for a decision that is not compiled.
pub async fn publish(
    db: &DatabaseConnection,
    who: Publisher<'_>,
    name: &str,
    b: PublishBuild,
) -> Result<Published, StartError> {
    if !may_publish(who.apps, db, who.caller, who.org_id).await {
        return Err(StartError::NotFound(format!("decision `{name}` not found")));
    }
    let compiled = compiled_hash(db, who.workspace_id, name).await?;
    let module_sha256 = check(who.apps, &b).map_err(bad)?;
    let build_id = b.build_id.clone().unwrap_or_else(|| {
        format!(
            "{}-{}",
            Utc::now().format("%Y%m%d%H%M%S"),
            &module_sha256[..12]
        )
    });
    let row = decision_builds::Model {
        id: Uuid::new_v4(),
        workspace_id: who.workspace_id,
        decision_name: name.to_string(),
        build_id,
        module_sha256,
        file_sha256: b.file_sha256.to_ascii_lowercase(),
        commit_sha: b.commit_sha,
        published_by: who.user_id,
        created_at: Utc::now().into(),
    };
    claim(db, &row, name).await?;
    let files = vec![(DECISION_MODULE_PATH.to_string(), b.module.into_bytes())];
    let stored = who
        .apps
        .put_build(store_key(who.workspace_id, name), &row.build_id, files)
        .await;
    if let Err(e) = stored {
        // Release the id so a retry can use it; nothing points at the row yet.
        if let Err(del) = decision_builds::Entity::delete_by_id(row.id).exec(db).await {
            tracing::warn!(error = %del, build = %row.build_id, "releasing an unstored decision build");
        }
        return Err(StartError::Internal(format!("storing the build: {e}")));
    }
    point(db, &who, name, "staging", row.id)
        .await
        .map_err(internal("pointing staging at the build"))?;
    if let Some(keep) = oxy_surface_core::config::BootConfig::current()
        .decision_retention
        .builds_kept
    {
        super::retention::builds::prune_with_bytes(db, who.apps, who.workspace_id, name, keep)
            .await;
    }
    let matches_compiled = compiled.as_deref() == Some(row.file_sha256.as_str());
    tracing::info!(workspace_id = %who.workspace_id, decision = %name, build = %row.build_id, "decision build published to staging");
    Ok(Published {
        build: row.into(),
        environment: "staging",
        matches_compiled,
    })
}

/// Point decision `name`'s production at `p.build_id`, or at staging's build.
pub async fn promote(
    db: &DatabaseConnection,
    who: Publisher<'_>,
    name: &str,
    p: Promote,
) -> Result<BuildView, StartError> {
    if !may_publish(who.apps, db, who.caller, who.org_id).await {
        return Err(StartError::NotFound(format!("decision `{name}` not found")));
    }
    let build = match &p.build_id {
        Some(id) => decision_builds::Entity::find()
            .filter(decision_builds::Column::WorkspaceId.eq(who.workspace_id))
            .filter(decision_builds::Column::DecisionName.eq(name))
            .filter(decision_builds::Column::BuildId.eq(id.as_str()))
            .one(db)
            .await
            .map_err(internal("reading the build"))?
            .ok_or_else(|| bad(format!("decision `{name}` has no build `{id}`")))?,
        None => serving(db, who.workspace_id, name, "staging")
            .await
            .map_err(internal("reading staging's build"))?
            .ok_or_else(|| {
                bad(format!(
                    "decision `{name}` has no staging build to promote: publish one with \
                     `oxyc decision publish {name}`"
                ))
            })?,
    };
    point(db, &who, name, "production", build.id)
        .await
        .map_err(internal("pointing production at the build"))?;
    tracing::info!(workspace_id = %who.workspace_id, decision = %name, build = %build.build_id, "decision build promoted to production");
    Ok(build.into())
}

/// Decision `name`'s builds and what each environment serves.
pub async fn list(
    db: &DatabaseConnection,
    who: Publisher<'_>,
    name: &str,
) -> Result<BuildList, StartError> {
    if !may_publish(who.apps, db, who.caller, who.org_id).await {
        return Err(StartError::NotFound(format!("decision `{name}` not found")));
    }
    let compiled_file_sha256 = match compiled_hash(db, who.workspace_id, name).await {
        Ok(h) => h,
        Err(StartError::NotFound(_) | StartError::NotCompiled(_)) => None,
        Err(e) => return Err(e),
    };
    let read = internal("reading the decision's builds");
    let builds = decision_builds::Entity::find()
        .filter(decision_builds::Column::WorkspaceId.eq(who.workspace_id))
        .filter(decision_builds::Column::DecisionName.eq(name))
        .order_by_desc(decision_builds::Column::CreatedAt)
        .limit(LIST_LIMIT)
        .all(db)
        .await
        .map_err(&read)?;
    let production = serving(db, who.workspace_id, name, "production")
        .await
        .map_err(&read)?;
    let staging = serving(db, who.workspace_id, name, "staging")
        .await
        .map_err(&read)?;
    Ok(BuildList {
        production: production.map(Into::into),
        staging: staging.map(Into::into),
        builds: builds.into_iter().map(Into::into).collect(),
        compiled_file_sha256,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build(module: &str, file: &str, id: Option<&str>) -> PublishBuild {
        PublishBuild {
            module: module.into(),
            file_sha256: file.into(),
            commit_sha: None,
            build_id: id.map(String::from),
        }
    }

    #[test]
    fn decision_build_check_hashes_the_module_and_lists_every_problem() {
        let file = "a".repeat(64);
        let ok = check(
            crate::no_runtime::apps(),
            &build("export const policy = () => ({});", &file, Some("b-1")),
        );
        assert_eq!(
            ok.unwrap(),
            hex::encode(Sha256::digest(b"export const policy = () => ({});"))
        );
        let why = check(crate::no_runtime::apps(), &build(" ", "nope", Some("../x"))).unwrap_err();
        assert!(why.contains("`module` is empty"), "{why}");
        assert!(why.contains("file_sha256"), "{why}");
        assert!(why.contains("build id `../x`"), "{why}");
    }

    #[test]
    fn decision_store_key_is_fixed_per_workspace_and_decision() {
        let ws = Uuid::parse_str("0f8fad5b-d9cb-469f-a165-70867728950e").unwrap();
        assert_eq!(store_key(ws, "restock"), store_key(ws, "restock"));
        assert_ne!(store_key(ws, "restock"), store_key(ws, "other"));
        assert_ne!(store_key(ws, "restock"), store_key(Uuid::nil(), "restock"));
    }
}
