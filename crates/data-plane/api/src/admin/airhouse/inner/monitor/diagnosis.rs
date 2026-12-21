//! The diagnosis switch of a workspace's tenant: structured engine logs for N
//! minutes, on every pod that holds an instance of it.
//!
//! `GET`, `POST` and `DELETE /admin/workspaces/{workspace_id}/airhouse/diagnostics`.
//! Like [`super::super::limits`], the routes are declared and fenced in
//! [`crate::admin::airhouse`]; this file does the work.
//!
//! **The engine's switch is per pod**, and a tenant is resident on the pods that
//! served it, so Oxy asks every data-plane pod of every configured pool (found the
//! way the monitor finds them) and reports each pod's own answer. The route's HTTP
//! status is about Oxy's own preconditions (no tenant, tenant being removed, Airhouse
//! not configured, minutes out of range); what the **engine** said is in the body, as
//! one [`DiagnosisState`] for the whole and one [`PodOutcome`] per pod, so the console
//! tells an engine that cannot do this from one that is idle, one with no token and one
//! that is down. The answer table is the engine's, read once by
//! [`::airhouse::stats::v1::diagnosis_refusal`].
//!
//! The logs themselves are written by the engine to its own log on target
//! `airhouse::diagnostics`; they are read in the log pipeline, not here.

use ::airhouse::stats::StatsError;
use ::airhouse::stats::data_planes::DataPlanePool;
use ::airhouse::stats::v1::{
    DIAGNOSIS_DEFAULT_MINUTES, DIAGNOSIS_MAX_MINUTES, DiagnosisBody, DiagnosisRefusal, Enveloped,
    diagnosis_refusal,
};
use axum::http::StatusCode;
use chrono::DateTime;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::super::limits::{LimitsFailure, tenant_id_of};
use super::common::{Ctx, PodsRead, Reading, pod_label, read_pods};

/// Where the engine writes the entries, said in the console in one line.
pub const LOG_TARGET: &str = "airhouse::diagnostics";

/// The body of a `POST`. Unknown fields are refused, as the limits body refuses them.
/// `minutes` is a signed number so that `0` or `-5` is Oxy's 400 with the bounds in
/// it, and not a deserializer's.
#[derive(Debug, Clone, Copy, Default, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct DiagnosisRequest {
    #[serde(default)]
    pub minutes: Option<i64>,
}

/// What to do on every pod.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiagnosisAction {
    Read,
    On { minutes: Option<u32> },
    Off,
}

/// What one pod said, as one word.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PodOutcome {
    /// The switch is on for the tenant on this pod.
    On,
    /// The pod answered and it is off.
    Off,
    /// The tenant has no instance on this pod.
    Idle,
    /// This pod's engine has no such route (an older version).
    Unsupported,
    /// The pod has no monitoring token, so it refuses to switch anything.
    Forbidden,
    /// The pod rejected Oxy's monitoring token.
    Rejected,
    /// The pod answered 503: it is not a data-plane pod, or cannot serve this now.
    Unavailable,
    /// The pod did not answer.
    Unreachable,
    /// Anything else the pod answered, with its words in `message`.
    Failed,
}

/// The whole, from the pods. See [`headline`] for how pods fold into one.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosisState {
    On,
    Off,
    Idle,
    Unsupported,
    Forbidden,
    Rejected,
    Unavailable,
    Unreachable,
    Failed,
    /// Oxy has no data-plane pods to ask (`AIRHOUSE_DP_STATS_HOSTS` is unset).
    NoPods,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct PodDiagnosis {
    pub pod: String,
    pub pod_address: String,
    pub outcome: PodOutcome,
    /// What the switch is set to, only when the pod answered with it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub types: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub until: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remaining_seconds: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entries_emitted: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entries_dropped: Option<u64>,
    /// The pod's own words, for an answer Oxy has no sentence for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Diagnosis {
    pub tenant: String,
    pub state: DiagnosisState,
    /// When the switch turns itself off: the latest of the pods that have it on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub until: Option<String>,
    /// The most any pod has left.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remaining_seconds: Option<u64>,
    pub default_minutes: u32,
    pub max_minutes: u32,
    pub log_target: &'static str,
    pub pods: Vec<PodDiagnosis>,
    /// Why a pool's pods could not be found, for a pool that named none.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pool_errors: Vec<String>,
}

/// A minutes value Oxy will send: whole, 1 to [`DIAGNOSIS_MAX_MINUTES`], or none for
/// the engine's default. Checked before any pod is called, so a value the engine would
/// refuse never leaves Oxy.
pub fn validate_minutes(minutes: Option<i64>) -> Result<Option<u32>, LimitsFailure> {
    match minutes {
        None => Ok(None),
        Some(m) if (1..=i64::from(DIAGNOSIS_MAX_MINUTES)).contains(&m) => Ok(Some(m as u32)),
        Some(m) => Err((
            StatusCode::BAD_REQUEST,
            format!("minutes must be from 1 to {DIAGNOSIS_MAX_MINUTES} (got {m})"),
        )),
    }
}

/// One pod's answer as an outcome, and the pod's words when Oxy has no sentence for them.
pub(super) fn outcome_of(
    answer: &Result<Enveloped<DiagnosisBody>, StatsError>,
) -> (PodOutcome, Option<String>) {
    match answer {
        Ok(a) if a.body.active => (PodOutcome::On, None),
        Ok(_) => (PodOutcome::Off, None),
        Err(e) => match diagnosis_refusal(e) {
            DiagnosisRefusal::NoInstance => (PodOutcome::Idle, None),
            DiagnosisRefusal::NoRoute => (PodOutcome::Unsupported, None),
            DiagnosisRefusal::NoToken => (PodOutcome::Forbidden, None),
            DiagnosisRefusal::TokenRejected => (PodOutcome::Rejected, None),
            DiagnosisRefusal::NotAvailable => (PodOutcome::Unavailable, None),
            DiagnosisRefusal::Unreachable => (PodOutcome::Unreachable, Some(e.to_string())),
            DiagnosisRefusal::BadRequest | DiagnosisRefusal::Other => {
                (PodOutcome::Failed, Some(e.to_string()))
            }
        },
    }
}

/// Many pods, one word. A pod that has the switch decides: any on is **on**, else any
/// off is **off** (the switch is reachable and idle of work). Otherwise nothing could
/// be switched, and the most actionable reason wins: a missing or rejected token (a
/// setting to fix) before a pod that is down, before an engine too old, before a tenant
/// with no instance (which needs nothing but a query). Pods that are too old mixed with
/// pods that have no instance are **unsupported**: the tenant may be on the old one.
pub fn headline(outcomes: &[PodOutcome]) -> DiagnosisState {
    use PodOutcome as P;
    let any = |o: P| outcomes.contains(&o);
    if outcomes.is_empty() {
        DiagnosisState::NoPods
    } else if any(P::On) {
        DiagnosisState::On
    } else if any(P::Off) {
        DiagnosisState::Off
    } else if any(P::Forbidden) {
        DiagnosisState::Forbidden
    } else if any(P::Rejected) {
        DiagnosisState::Rejected
    } else if any(P::Unavailable) {
        DiagnosisState::Unavailable
    } else if any(P::Unreachable) {
        DiagnosisState::Unreachable
    } else if any(P::Failed) {
        DiagnosisState::Failed
    } else if any(P::Unsupported) {
        DiagnosisState::Unsupported
    } else {
        DiagnosisState::Idle
    }
}

/// The later of two RFC 3339 times, as the text it was sent in. A time that does not
/// parse never wins over one that does.
fn later(a: Option<String>, b: &Option<String>) -> Option<String> {
    let at = |s: &str| DateTime::parse_from_rfc3339(s).ok();
    match (a, b) {
        (None, b) => b.clone(),
        (a, None) => a,
        (Some(a), Some(b)) => match (at(&a), at(b)) {
            (Some(x), Some(y)) if y > x => Some(b.clone()),
            (None, Some(_)) => Some(b.clone()),
            _ => Some(a),
        },
    }
}

/// The answer, from what every pod said. Pure.
pub(super) fn assemble(
    tenant: &str,
    pods: &PodsRead<Result<Enveloped<DiagnosisBody>, StatsError>>,
) -> Diagnosis {
    let mut out = Vec::new();
    for pod in pods.all() {
        let Reading::Ok(answer) = &pod.reading else {
            continue;
        };
        let (outcome, message) = outcome_of(answer);
        let (label, body) = match answer {
            Ok(a) => (pod_label(&a.envelope.pod, &pod.address), Some(&a.body)),
            Err(_) => (pod.address.clone(), None),
        };
        let on = outcome == PodOutcome::On;
        out.push(PodDiagnosis {
            pod: label,
            pod_address: pod.address.clone(),
            outcome,
            types: body
                .filter(|_| on)
                .map(|b| b.types.clone())
                .unwrap_or_default(),
            until: body.filter(|_| on).and_then(|b| b.until.clone()),
            remaining_seconds: body.filter(|_| on).and_then(|b| b.remaining_seconds),
            entries_emitted: body.and_then(|b| b.entries_emitted),
            entries_dropped: body.and_then(|b| b.entries_dropped),
            message,
        });
    }
    let pool_errors: Vec<String> = pods.pools.iter().filter_map(|p| p.error.clone()).collect();
    let mut state = headline(&out.iter().map(|p| p.outcome).collect::<Vec<_>>());
    // A pool that cannot be resolved is a pod that cannot be reached, not an
    // absence of pods: nothing was asked.
    if out.is_empty() && !pool_errors.is_empty() {
        state = DiagnosisState::Unreachable;
    }
    let until = out
        .iter()
        .filter(|p| p.outcome == PodOutcome::On)
        .fold(None, |acc, p| later(acc, &p.until));
    let remaining_seconds = out
        .iter()
        .filter(|p| p.outcome == PodOutcome::On)
        .filter_map(|p| p.remaining_seconds)
        .max();
    Diagnosis {
        tenant: tenant.to_string(),
        state,
        until,
        remaining_seconds,
        default_minutes: DIAGNOSIS_DEFAULT_MINUTES,
        max_minutes: DIAGNOSIS_MAX_MINUTES,
        log_target: LOG_TARGET,
        pods: out,
        pool_errors,
    }
}

/// Do `action` for `tenant` on every pod of `pools`.
pub(super) async fn run(
    pools: &[DataPlanePool],
    tenant: &str,
    action: DiagnosisAction,
) -> Diagnosis {
    let id = tenant.to_string();
    let pods = read_pods(pools, move |pod| {
        let id = id.clone();
        async move {
            Reading::Ok(match action {
                DiagnosisAction::Read => pod.v1_diagnosis(&id).await,
                DiagnosisAction::On { minutes } => pod.v1_diagnosis_on(&id, minutes).await,
                DiagnosisAction::Off => pod.v1_diagnosis_off(&id).await,
            })
        }
    })
    .await;
    assemble(tenant, &pods)
}

fn not_configured() -> LimitsFailure {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        "Airhouse is not configured on this deployment".into(),
    )
}

/// The switch's state for the workspace's tenant, on every pod.
pub async fn get_diagnosis(workspace_id: Uuid) -> Result<Diagnosis, LimitsFailure> {
    act(workspace_id, DiagnosisAction::Read).await
}

/// Turn it on for `minutes` (the engine's default when none), or restart its clock.
/// The caller has been fenced to the workspace's org.
pub async fn start_diagnosis(
    workspace_id: Uuid,
    minutes: Option<i64>,
) -> Result<Diagnosis, LimitsFailure> {
    let minutes = validate_minutes(minutes)?;
    act(workspace_id, DiagnosisAction::On { minutes }).await
}

/// Turn it off. Idempotent.
pub async fn stop_diagnosis(workspace_id: Uuid) -> Result<Diagnosis, LimitsFailure> {
    act(workspace_id, DiagnosisAction::Off).await
}

async fn act(workspace_id: Uuid, action: DiagnosisAction) -> Result<Diagnosis, LimitsFailure> {
    let tenant = tenant_id_of(workspace_id).await?;
    let ctx = Ctx::from_env().ok_or_else(not_configured)?;
    Ok(run(&ctx.pools, &tenant, action).await)
}

#[cfg(test)]
mod tests;
