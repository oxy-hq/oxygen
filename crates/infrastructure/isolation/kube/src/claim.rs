//! The pure half of acquiring and re-attaching: checking a request against
//! the config, the SandboxClaim manifest, the owner labels and deadline
//! annotations a claim carries, and reading a claim's status.

use std::collections::BTreeMap;
use std::time::Duration;

use chrono::{DateTime, SecondsFormat, Utc};
use oxy_isolation::{AcquireRequest, Capabilities, Grant, IsolationError, Level, Owner, Refused};
use serde_json::{Value, json};

use crate::config::{KubeConfig, KubeProfile};

pub const CLAIM_GROUP: &str = "extensions.agents.x-k8s.io";
pub const SANDBOX_GROUP: &str = "agents.x-k8s.io";
pub const VERSION: &str = "v1beta1";
/// A Sandbox that adopted a warm-pool pod names it here; else the pod has the
/// Sandbox's own name.
pub const POD_NAME_ANNOTATION: &str = "agents.x-k8s.io/pod-name";
/// The absolute TTL deadline (RFC 3339), which the idle timeout never passes.
pub const EXPIRES_AT_ANNOTATION: &str = "oxy.tech/expires-at";
/// The idle timeout in whole seconds; absent when there is none.
pub const IDLE_SECONDS_ANNOTATION: &str = "oxy.tech/idle-seconds";
/// The TTL asked for, in whole seconds, so a re-attached grant can report it.
pub const TTL_SECONDS_ANNOTATION: &str = "oxy.tech/ttl-seconds";

const LABEL_PROFILE: &str = "oxy.tech/profile";
const LABEL_OWNER: &str = "oxy.tech/owner";
const LABEL_ORG: &str = "oxy.tech/owner-org";
const LABEL_WORKSPACE: &str = "oxy.tech/owner-workspace";

/// What this backend has beyond the core.
pub const CAPABILITIES: Capabilities = Capabilities {
    stream_stdin: true,
    reattach: true,
    run_code: false,
};

/// Refuse everything the backend cannot give, before any API call. Returns the
/// profile that serves the request.
pub fn check_request<'a>(
    config: &'a KubeConfig,
    request: &AcquireRequest,
) -> Result<&'a KubeProfile, IsolationError> {
    request.validate()?;
    if let Err(missing) = CAPABILITIES.covers(&request.needs) {
        return Err(IsolationError::refused(
            Refused::Capability,
            format!("the kubernetes backend has no {missing}"),
        ));
    }
    let profile = config
        .profiles
        .get(request.profile.as_str())
        .ok_or_else(|| {
            IsolationError::refused(
                Refused::Profile,
                format!("no profile {:?} is configured", request.profile.as_str()),
            )
        })?;
    // The backend's level is MicroVm, the strongest, so `min_level` always fits.
    debug_assert!(request.min_level <= Level::MicroVm);
    if !profile.network.honours(&request.network) {
        return Err(IsolationError::refused(
            Refused::Network,
            format!(
                "profile {:?} gives network {:?}, asked for {:?}",
                request.profile.as_str(),
                profile.network,
                request.network
            ),
        ));
    }
    if !profile.resources.covers(&request.resources) {
        return Err(IsolationError::refused(
            Refused::Resources,
            format!(
                "profile {:?} gives {:?}, asked for {:?}",
                request.profile.as_str(),
                profile.resources,
                request.resources
            ),
        ));
    }
    if request.ttl.as_secs() == 0 {
        return Err(IsolationError::refused(
            Refused::Ttl,
            "ttl is under one second",
        ));
    }
    if request.idle_timeout.is_some_and(|idle| idle.as_secs() == 0) {
        return Err(IsolationError::refused(
            Refused::Ttl,
            "idle timeout is under one second",
        ));
    }
    Ok(profile)
}

/// The whole seconds the claim lives; what the grant reports.
pub fn granted_ttl(request: &AcquireRequest) -> Duration {
    Duration::from_secs(request.ttl.as_secs())
}

/// The absolute deadline of a TTL counted from `now`, in whole seconds.
pub fn expires_at(now: DateTime<Utc>, ttl: Duration) -> DateTime<Utc> {
    now + chrono::Duration::seconds(ttl.as_secs() as i64)
}

/// When the reaper (`spec.lifecycle.shutdownTime`) should fire: `idle` from
/// `now`, but never past the TTL deadline. With no idle timeout, the deadline.
pub fn shutdown_time(
    now: DateTime<Utc>,
    expires_at: DateTime<Utc>,
    idle: Option<Duration>,
) -> DateTime<Utc> {
    match idle {
        Some(idle) => (now + chrono::Duration::seconds(idle.as_secs() as i64)).min(expires_at),
        None => expires_at,
    }
}

fn grant(profile: &KubeProfile, ttl: Duration, idle: Option<Duration>, reattach: bool) -> Grant {
    Grant {
        level: Level::MicroVm,
        network: profile.network.clone(),
        network_enforced: true,
        resources: profile.resources,
        resources_enforced: true,
        ttl,
        idle_timeout: idle,
        capabilities: Capabilities {
            reattach,
            ..CAPABILITIES
        },
        scratch_dir: profile.scratch_dir.clone(),
    }
}

pub fn grant_for(profile: &KubeProfile, request: &AcquireRequest) -> Grant {
    grant(
        profile,
        granted_ttl(request),
        request.idle_timeout,
        request.needs.reattach,
    )
}

/// The label selector of `org`'s claims.
pub fn org_selector(org: uuid::Uuid) -> String {
    format!("{LABEL_ORG}={org}")
}

/// The labels that say whose a claim is: exactly these, per owner.
pub fn owner_labels(owner: &Owner) -> BTreeMap<&'static str, String> {
    let mut labels = BTreeMap::new();
    match owner {
        Owner::Org(org) => {
            labels.insert(LABEL_ORG, org.to_string());
        }
        Owner::Workspace { org, workspace } => {
            labels.insert(LABEL_ORG, org.to_string());
            labels.insert(LABEL_WORKSPACE, workspace.to_string());
        }
        Owner::Platform => {
            labels.insert(LABEL_OWNER, "platform".to_string());
        }
    }
    labels
}

/// The SandboxClaim to create. The claim's only link to a pool is
/// `spec.warmPoolRef.name`; the controller deletes it at `shutdownTime`.
///
/// The idle timeout counts from the end of `wait`, the longest acquire waits
/// for a pod: a claim made with `now + idle` is reaped before it binds when the
/// pool is empty and the wait outlasts a short idle timeout (seen on oxy-dev,
/// 2026-12-17). Acquire restarts the idle clock once the claim is ready.
pub fn claim_manifest(
    profile_name: &str,
    profile: &KubeProfile,
    request: &AcquireRequest,
    now: DateTime<Utc>,
    wait: Duration,
) -> Value {
    let deadline = expires_at(now, request.ttl);
    let wait_secs = wait.as_secs() + u64::from(wait.subsec_nanos() > 0);
    let waited = now + chrono::Duration::seconds(wait_secs as i64);
    let shutdown = shutdown_time(waited, deadline, request.idle_timeout);
    let mut labels = serde_json::Map::new();
    labels.insert(LABEL_PROFILE.into(), json!(profile_name));
    for (k, v) in owner_labels(&request.owner) {
        labels.insert(k.into(), json!(v));
    }
    let mut annotations = serde_json::Map::new();
    annotations.insert(
        "oxy.tech/purpose".into(),
        json!(request.purpose.chars().take(120).collect::<String>()),
    );
    annotations.insert(
        EXPIRES_AT_ANNOTATION.into(),
        json!(deadline.to_rfc3339_opts(SecondsFormat::Secs, true)),
    );
    annotations.insert(
        TTL_SECONDS_ANNOTATION.into(),
        json!(request.ttl.as_secs().to_string()),
    );
    if let Some(idle) = request.idle_timeout {
        annotations.insert(
            IDLE_SECONDS_ANNOTATION.into(),
            json!(idle.as_secs().to_string()),
        );
    }
    json!({
        "apiVersion": format!("{CLAIM_GROUP}/{VERSION}"),
        "kind": "SandboxClaim",
        "metadata": {
            "generateName": "oxy-",
            "labels": labels,
            "annotations": annotations,
        },
        "spec": {
            "warmPoolRef": { "name": profile.warm_pool },
            "lifecycle": {
                "shutdownTime": shutdown.to_rfc3339_opts(SecondsFormat::Secs, true),
                "shutdownPolicy": "Delete",
            },
        },
    })
}

/// The merge patch that moves the reaper.
pub fn shutdown_patch(shutdown: DateTime<Utc>) -> Value {
    json!({ "spec": { "lifecycle": { "shutdownTime": shutdown.to_rfc3339_opts(SecondsFormat::Secs, true) } } })
}

/// A claim name is a DNS subdomain; anything else cannot be one of ours, and
/// is never put into a request path.
pub fn is_claim_name(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 253
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'.')
        && !id.starts_with(['-', '.'])
        && !id.ends_with(['-', '.'])
}

/// What a re-attachable claim says about itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attachable {
    pub profile: String,
    pub ttl: Duration,
    pub idle: Option<Duration>,
    pub expires_at: DateTime<Utc>,
}

/// Whether a claim with these labels and annotations is `owner`'s, labelled by
/// this backend, and not past its deadline. `None` for every other case, so a
/// caller cannot say which: not the owner's, not ours, expired, malformed.
pub fn check_attachable(
    labels: Option<&BTreeMap<String, String>>,
    annotations: Option<&BTreeMap<String, String>>,
    owner: &Owner,
    now: DateTime<Utc>,
) -> Option<Attachable> {
    let labels = labels?;
    let annotations = annotations?;
    let expected = owner_labels(owner);
    for key in [LABEL_OWNER, LABEL_ORG, LABEL_WORKSPACE] {
        if labels.get(key) != expected.get(key) {
            return None;
        }
    }
    let profile = labels.get(LABEL_PROFILE).filter(|p| !p.is_empty())?.clone();
    let expires_at: DateTime<Utc> = annotations.get(EXPIRES_AT_ANNOTATION)?.parse().ok()?;
    if expires_at <= now {
        return None;
    }
    let secs = |key: &str| annotations.get(key)?.parse::<u64>().ok().filter(|s| *s > 0);
    let ttl = Duration::from_secs(secs(TTL_SECONDS_ANNOTATION)?);
    let idle = match annotations.get(IDLE_SECONDS_ANNOTATION) {
        Some(_) => Some(Duration::from_secs(secs(IDLE_SECONDS_ANNOTATION)?)),
        None => None,
    };
    Some(Attachable {
        profile,
        ttl,
        idle,
        expires_at,
    })
}

/// The grant of a re-attached environment, from the config and the claim.
pub fn grant_for_attached(profile: &KubeProfile, attachable: &Attachable) -> Grant {
    grant(profile, attachable.ttl, attachable.idle, true)
}

/// Whether the claim's `Ready` condition is `True`.
pub fn claim_ready(claim: &Value) -> bool {
    claim["status"]["conditions"].as_array().is_some_and(|cs| {
        cs.iter()
            .any(|c| c["type"] == "Ready" && c["status"] == "True")
    })
}

/// The Sandbox a ready claim bound.
pub fn sandbox_name(claim: &Value) -> Option<&str> {
    claim["status"]["sandbox"]["name"]
        .as_str()
        .filter(|n| !n.is_empty())
}

/// The pod behind a Sandbox: its pod-name annotation, else its own name.
pub fn pod_name(sandbox_name: &str, annotation: Option<&str>) -> String {
    annotation
        .filter(|a| !a.is_empty())
        .unwrap_or(sandbox_name)
        .to_string()
}

#[cfg(test)]
#[path = "claim_tests.rs"]
mod tests;
