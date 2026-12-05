//! Which build's module a run opens: the decision build its environment serves now
//! (`decision_environments`), production unless the run asked for staging. A decision
//! belongs to no app, so no app's build is read.
//!
//! The build must have been made from the decision file compiled at the run's revision: a
//! module built against another file may read and write parameters the run's spec does not
//! declare, so a build whose recorded file hash differs is refused, naming the fix. A row
//! compiled before the hash was recorded has none to compare and is opened.

use entity::decision_definitions;
use oxy_surface_core::decision_seam::{DECISION_MODULE_PATH, OpenDecisionModule};
use sea_orm::{DatabaseConnection, EntityTrait};

use super::builds::{serving, store_key};
use super::payload::DecisionRunPayload;

/// The open request for the run's decision, minus the limits the caller adds.
pub async fn locate(
    db: &DatabaseConnection,
    payload: &DecisionRunPayload,
) -> Result<OpenDecisionModule, String> {
    let name = payload.decision_name.as_str();
    let env = payload.environment.as_str();
    let build = serving(db, payload.workspace_id, name, env)
        .await
        .map_err(|e| format!("looking up decision `{name}`'s {env} build: {e}"))?
        .ok_or_else(|| {
            format!(
                "decision `{name}` has no {env} build: publish one with `oxyc decision publish {name}`"
            )
        })?;
    let compiled =
        decision_definitions::Entity::find_by_id((payload.revision_id, name.to_string()))
            .one(db)
            .await
            .map_err(|e| format!("reading decision `{name}`: {e}"))?
            .and_then(|row| row.file_sha256);
    if let Some(problem) = file_mismatch(
        name,
        env,
        &build.build_id,
        &build.file_sha256,
        compiled.as_deref(),
    ) {
        return Err(problem);
    }
    Ok(OpenDecisionModule {
        org_id: payload.org_id,
        project_id: payload.workspace_id,
        decision: name.to_string(),
        store_id: store_key(payload.workspace_id, name),
        build_id: build.build_id,
        module_path: DECISION_MODULE_PATH.to_string(),
        environment: payload.environment.app_environment(),
        seed: 0,
        heap_mb: 0,
    })
}

/// Why build `build_id` (made from the file hashed `built`) may not run against the file
/// compiled as `compiled`, if it may not.
pub fn file_mismatch(
    name: &str,
    env: &str,
    build_id: &str,
    built: &str,
    compiled: Option<&str>,
) -> Option<String> {
    let compiled = compiled?;
    (!built.eq_ignore_ascii_case(compiled)).then(|| {
        format!(
            "decision `{name}`'s {env} build {build_id} was built from another version of its \
             `.decision.yml` (sha256 {}) than the one compiled now ({}): republish it with \
             `oxyc decision publish {name}`",
            &built[..built.len().min(12)],
            &compiled[..compiled.len().min(12)]
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decision_build_of_another_file_is_refused_naming_the_fix() {
        let (a, b) = ("a".repeat(64), "b".repeat(64));
        assert_eq!(
            file_mismatch("restock", "production", "b1", &a, Some(&a)),
            None
        );
        assert_eq!(
            file_mismatch("restock", "production", "b1", &a, Some(&a.to_uppercase())),
            None
        );
        assert_eq!(file_mismatch("restock", "production", "b1", &a, None), None);
        let why = file_mismatch("restock", "staging", "b1", &a, Some(&b)).unwrap();
        assert!(why.contains("staging build b1"), "{why}");
        assert!(why.contains("oxyc decision publish restock"), "{why}");
    }
}
