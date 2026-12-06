//! What a publish that names a sandbox checks and moves
//! (`internal-docs/custom-app-sandboxes.md` §5.2). `custom_apps_publish`
//! stores the build exactly as it stores any other; these are the places a
//! sandbox publish differs, kept out of that file:
//!
//! * [`target_of`] — the request's `environment` field to a [`PublishTarget`];
//! * [`admit_target`] — who may publish to a sandbox, and that the sandbox exists;
//! * [`move_pointer`] — the sandbox's pointer, and nothing else.
//!
//! The queueing half (the sandbox's migrations) stays with the sandboxes in
//! `custom_apps_sandboxes::publish`.
//!
//! **A sandbox publish never touches the app.** It does not create or rename
//! the app row, move staging's pointer, register a
//! schedule, or apply a migration to production or to staging's schema on the
//! org's OLTP staging branch. Two sandboxes of one app must not fight over
//! production's label.

use entity::{app_environments, apps};
use oxy_surface_core::custom_app_environment::AppEnvironment;
use sea_orm::{DatabaseConnection, DbErr, EntityTrait, TransactionTrait};
use uuid::Uuid;

use crate::custom_apps_agent_draft;
use crate::custom_apps_env_resolve::may_open_environment;
use crate::custom_apps_environments::{EnvAction, record_move};
use crate::custom_apps_publish::{
    PublishError, PublishInput, PublishTarget, ensure_same_workspace,
};

/// The credential a publish request arrived with, as far as its target cares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PublishCredential {
    /// A session, a legacy key, or a personal or service-account token.
    Other,
    /// An `oxypublish_` token: the channels only, never a sandbox.
    PublishToken,
    /// A sandbox agent token (`oxy_sbx_`): a sandbox only, never the channels.
    SandboxAgent,
    /// A sandbox agent token granted the **staging** of at least one app: a
    /// sandbox, or a draft to staging (`agent_draft`). Whether it holds the
    /// staging of the app this publish names is decided once that app is
    /// known.
    StagingAgent,
}

impl PublishCredential {
    /// The credential of a request: the publish-token marker, or the kind of
    /// token the user authenticated with.
    pub fn of(
        user: &oxy_authz::AuthenticatedUser,
        marker: Option<&oxy_authn::types::AppPublishTokenAuth>,
    ) -> Self {
        let agent = user
            .credential
            .as_ref()
            .filter(|credential| credential.is_sandbox_agent());
        match (marker, agent) {
            (Some(_), _) => Self::PublishToken,
            (None, Some(agent)) if agent.stages_any_app() => Self::StagingAgent,
            (None, Some(_)) => Self::SandboxAgent,
            (None, None) => Self::Other,
        }
    }

    /// Whether the credential is a sandbox agent token, with staging or not.
    pub fn is_agent(self) -> bool {
        matches!(self, Self::SandboxAgent | Self::StagingAgent)
    }
}

/// The target a publish request names. `environment` absent or empty is
/// today's publish. Otherwise it must be a sandbox's name
/// (`InvalidEnvironment`), must not arrive with `promote` or
/// `channel=published` (`SandboxWithPromote`), and must not be authenticated
/// by a publish token (`SandboxRefused`).
///
/// A sandbox agent token is the other way round: it names a sandbox, and a
/// publish with no `environment`, or with `promote`, is `SandboxTokenRefused`.
///
/// One granted staging may also name `staging`: a draft, never a promote
/// ([`PublishTarget::AgentDraft`]). For every other credential — a token
/// minted without staging included — `staging` is `InvalidEnvironment`, as it
/// always was.
pub fn target_of(
    environment: Option<&str>,
    promote: bool,
    credential: PublishCredential,
) -> Result<PublishTarget, PublishError> {
    let agent = credential.is_agent();
    let Some(name) = environment.map(str::trim).filter(|name| !name.is_empty()) else {
        if agent {
            return Err(PublishError::SandboxTokenRefused);
        }
        return Ok(PublishTarget::Channels);
    };
    let named = AppEnvironment::parse(name);
    if named == Some(AppEnvironment::Staging) && credential == PublishCredential::StagingAgent {
        // Guard 1 of `agent_draft`: staging's pointer, never production's.
        if promote {
            return Err(PublishError::SandboxTokenRefused);
        }
        return Ok(PublishTarget::AgentDraft);
    }
    let Some(sandbox @ AppEnvironment::Dev { .. }) = named else {
        return Err(PublishError::InvalidEnvironment(name.to_string()));
    };
    if promote {
        if agent {
            return Err(PublishError::SandboxTokenRefused);
        }
        return Err(PublishError::SandboxWithPromote);
    }
    if credential == PublishCredential::PublishToken {
        return Err(PublishError::SandboxRefused);
    }
    Ok(PublishTarget::Sandbox(sandbox))
}

/// [`admit`] for whatever a publish targets, decided before the bundle is
/// inflated: `None` for the channels' publish, which this module has no say
/// over; `Some(the app's id)` for a sandbox that admits it, and for a sandbox
/// agent token's draft to staging (`agent_draft::admit_agent_draft`) — either
/// way the publish then leaves the app row as it finds it.
pub(crate) async fn admit_target(
    db: &DatabaseConnection,
    input: &PublishInput,
    app: Option<&apps::Model>,
    target: &PublishTarget,
) -> Result<Option<Uuid>, PublishError> {
    match target {
        PublishTarget::Channels => Ok(None),
        PublishTarget::Sandbox(environment) => admit(db, input, app, environment).await.map(Some),
        PublishTarget::AgentDraft => custom_apps_agent_draft::admit_agent_draft(db, input, app)
            .await
            .map(Some),
    }
}

/// Whether this publish may go to `environment`, checked after
/// `authorize_publish` and before the bundle is inflated. Answers the app's id.
///
/// In order: a machine token is no staff identity; the app must exist; the publisher must be allowed to open its
/// non-production environments (the rule that opens staging); the publish
/// must name the app's own workspace — a sandbox publish never re-homes an
/// app; and the sandbox must exist and not be on its way out.
async fn admit(
    db: &DatabaseConnection,
    input: &PublishInput,
    app: Option<&apps::Model>,
    environment: &AppEnvironment,
) -> Result<Uuid, PublishError> {
    // The publisher with the credential the request arrived with: a token that
    // carries no staff standing opens no sandbox.
    let (Some(_), Some(_), Some(caller), None, None) = (
        input.published_by,
        input.published_by_email.as_deref(),
        input.publisher.as_ref(),
        input.machine_app_id,
        input.published_via.as_ref(),
    ) else {
        return Err(PublishError::SandboxRefused);
    };
    let name = environment.name();
    let Some(app) = app else {
        return Err(PublishError::UnknownEnvironment { name });
    };
    // Asked of the one sandbox: a sandbox agent token opens only a sandbox it
    // created, of an app it is granted. For everyone else this is the app's
    // non-production rule, as before.
    if !may_open_environment(db, caller, app, environment).await {
        return Err(PublishError::SandboxRefused);
    }
    if ensure_same_workspace(db, app, input).await? {
        return Err(PublishError::ProjectMismatch {
            app_slug: app.slug.clone(),
            app_id: app.id,
            existing_project: app.project_id,
            requested_project: input.project_id,
        });
    }
    let row = app_environments::Entity::find_by_id((app.id, name.clone()))
        .one(db)
        .await
        .map_err(|e| PublishError::Db(e.to_string()))?;
    match row {
        Some(row) if row.deleting_at.is_none() => Ok(app.id),
        Some(_) => Err(PublishError::EnvironmentDeleting { name }),
        None => Err(PublishError::UnknownEnvironment { name }),
    }
}

/// Who moves a sandbox's pointer: the user the event names, and the sandbox
/// agent token the publish arrived with, when that is its credential.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Mover {
    pub actor: Option<Uuid>,
    /// `Some` holds the move to a sandbox that token created, decided on the
    /// row the move locks.
    pub own: Option<Uuid>,
}

/// Point the sandbox at `build_pk`, with its event, and move nothing else. A
/// sandbox deleted since [`admit`] has no row to move: `EnvironmentDeleting`,
/// and the caller rolls the stored build back. So does one a sandbox agent
/// token did not create, when the token is the mover.
pub(crate) async fn move_pointer(
    db: &DatabaseConnection,
    app_id: Uuid,
    environment: &AppEnvironment,
    build_pk: Uuid,
    mover: Mover,
) -> Result<(), PublishError> {
    let db_err = |e: DbErr| PublishError::Db(e.to_string());
    let txn = db.begin().await.map_err(db_err)?;
    let moved = async {
        if let Some(token) = mover.own
            && !oxy_custom_apps::sandbox_own::lock_own(&txn, app_id, environment, token).await?
        {
            return Err(DbErr::RecordNotFound(format!(
                "app {app_id} has no sandbox {environment} this token created"
            )));
        }
        let action = EnvAction::Publish;
        record_move(
            &txn,
            app_id,
            environment,
            Some(build_pk),
            action,
            mover.actor,
        )
        .await
    }
    .await;
    match moved {
        Ok(()) => txn.commit().await.map_err(db_err),
        Err(DbErr::RecordNotFound(_)) => Err(PublishError::EnvironmentDeleting {
            name: environment.name(),
        }),
        Err(e) => Err(db_err(e)),
    }
}

#[cfg(test)]
#[path = "custom_apps_sandbox_publish_tests.rs"]
mod tests;
