//! The per-org cap: at most N live claims per org, counted in the cluster.
//!
//! Every worker's acquire goes through one namespace, and each claim carries
//! its org (`oxy.tech/owner-org`, [`crate::claim::owner_labels`]), so the
//! cluster is the one count every worker agrees on: no table, no lock. The
//! check runs **after** the claim is made: the org's claims are listed and
//! ranked oldest first (creation time, then name), and a claim ranked past the
//! cap is deleted and refused as `Capacity`, which the callers wait on (an
//! agent or Airway run goes back on the queue). Checking before creating
//! would let two racing workers both through.
//!
//! `creationTimestamp` has one-second precision, so two claims of one second
//! tie and rank by name, which is random. A worker that listed straight after
//! its create could miss a same-second peer made a moment later that sorts
//! ahead of it, and both would stay. So the list waits [`SETTLE`] after the
//! create: every claim that can rank ahead of this one was stamped by the end
//! of this claim's second, and is in the list. Racing workers then see one
//! ranking, and exactly the later claims go. The bound: a peer whose create
//! is stamped but not yet stored [`SETTLE`] later still slips through, one
//! claim over the cap. The wait runs beside the bind, so it adds nothing to a
//! cold start and at most [`SETTLE`] to a warm one.
//!
//! Without a cap one org can take every sandbox the quota allows, and every
//! other org's runs wait behind it. Platform claims (probes) have no org and
//! are never capped.

use std::time::Duration;

use oxy_isolation::{IsolationError, Owner};
use uuid::Uuid;

/// How long after its create a claim's cap check lists the org's claims:
/// one second of `creationTimestamp` precision, and a margin for a peer's
/// create to be stored after it was stamped.
pub const SETTLE: Duration = Duration::from_millis(1500);

/// One live claim of the org: when it was made (Unix seconds, the
/// precision of `creationTimestamp`), and its name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrgClaim {
    pub created: Option<i64>,
    pub name: String,
}

/// The org a claim for `owner` counts against; `None` for the platform.
pub fn org_of(owner: &Owner) -> Option<Uuid> {
    match owner {
        Owner::Org(org) | Owner::Workspace { org, .. } => Some(*org),
        Owner::Platform => None,
    }
}

/// Whether `mine` is past the first `cap` of `claims`, ranked oldest first.
/// A claim not in the list (a list that missed it) ranks last.
pub fn over_cap(mut claims: Vec<OrgClaim>, mine: &str, cap: u32) -> bool {
    // A claim with no creation time yet ranks after every timed one.
    claims.sort_by(|a, b| {
        (a.created.is_none(), a.created, &a.name).cmp(&(b.created.is_none(), b.created, &b.name))
    });
    let rank = claims
        .iter()
        .position(|c| c.name == mine)
        .unwrap_or(claims.len());
    rank >= cap as usize
}

/// The error a claim past the cap is refused with: retryable.
pub fn refusal(cap: u32) -> IsolationError {
    IsolationError::Capacity(format!(
        "this org already holds its {cap} isolated environments (the per-org cap); \
         one frees up when another of its runs ends"
    ))
}

#[cfg(test)]
#[path = "org_cap_tests.rs"]
mod tests;
