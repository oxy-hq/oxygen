//! What the HTTP admission layer (`oxy-server`'s `admission`) reads about its
//! deployment: how much one replica takes on before it sheds.
//!
//! Two budgets, because the two kinds of traffic cost different things. A
//! **request** holds a slot until its response head exists and costs CPU, a
//! database connection and memory while it does. An **event stream** (a `GET`
//! that asks for `text/event-stream`) holds its slot until the stream ends,
//! hours later, and costs a socket, a task and a wake-up now and then. One
//! shared ceiling would let a room of idle tabs shed real work, or be set so
//! high for the tabs that it no longer bounds the work.

/// The request ceiling of an unconfigured replica.
pub const DEFAULT_MAX_INFLIGHT: usize = 1024;

/// One workspace's share of a ceiling when the deployment names none: a
/// quarter, so four busy workspaces are needed to fill a replica.
const WORKSPACE_SHARE: usize = 4;

/// The floor under a derived per-workspace share, so a deliberately small
/// ceiling does not leave a workspace with a handful of slots.
const WORKSPACE_FLOOR: usize = 64;

/// Open event streams one replica holds, as a multiple of its request
/// ceiling, when the deployment names none. An idle stream is far cheaper
/// than a request in flight, so the bound is memory and sockets rather than
/// CPU: 4,096 streams by default.
const STREAMS_PER_REQUEST_SLOT: usize = 4;

/// The four ceilings of the admission layer. Permissive: a value the process
/// cannot use (zero, negative, not a number) falls back to the default rather
/// than refusing the boot, because a replica that will not start sheds every
/// request, which is the outcome a ceiling exists to avoid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdmissionConfig {
    /// `OXY_MAX_INFLIGHT_REQUESTS`: requests in flight before the replica
    /// sheds.
    pub max_inflight: usize,
    /// `OXY_MAX_INFLIGHT_PER_WORKSPACE`: requests one workspace may have in
    /// flight. Unset, a quarter of [`Self::max_inflight`] (floor 64).
    ///
    /// The default follows the request ceiling, so on a single-tenant
    /// deployment raising `OXY_MAX_INFLIGHT_REQUESTS` alone gives its one
    /// workspace a quarter of the new headroom. Set this at or above the
    /// ceiling to make the per-workspace share a no-op there.
    pub per_workspace: usize,
    /// `OXY_MAX_INFLIGHT_STREAMS`: event streams held open before the replica
    /// refuses a new one. Unset, four times [`Self::max_inflight`].
    pub max_streams: usize,
    /// `OXY_MAX_INFLIGHT_STREAMS_PER_WORKSPACE`: event streams one workspace
    /// may hold open. Unset, a quarter of [`Self::max_streams`] (floor 64).
    pub streams_per_workspace: usize,
}

impl AdmissionConfig {
    /// Parse the ceilings from `var`, a lookup over variable names.
    pub fn parse(var: &dyn Fn(&str) -> Option<String>) -> Self {
        let max_inflight =
            positive(var("OXY_MAX_INFLIGHT_REQUESTS")).unwrap_or(DEFAULT_MAX_INFLIGHT);
        let max_streams = positive(var("OXY_MAX_INFLIGHT_STREAMS"))
            .unwrap_or_else(|| max_inflight.saturating_mul(STREAMS_PER_REQUEST_SLOT));
        Self {
            max_inflight,
            per_workspace: positive(var("OXY_MAX_INFLIGHT_PER_WORKSPACE"))
                .unwrap_or_else(|| workspace_share(max_inflight)),
            max_streams,
            streams_per_workspace: positive(var("OXY_MAX_INFLIGHT_STREAMS_PER_WORKSPACE"))
                .unwrap_or_else(|| workspace_share(max_streams)),
        }
    }
}

/// A usable ceiling, or `None` for a value that is absent or cannot be one.
/// Zero is not a ceiling: it would shed every request the replica is sent.
fn positive(raw: Option<String>) -> Option<usize> {
    raw.and_then(|v| v.trim().parse::<usize>().ok())
        .filter(|n| *n > 0)
}

fn workspace_share(ceiling: usize) -> usize {
    (ceiling / WORKSPACE_SHARE).max(WORKSPACE_FLOOR)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn parse(pairs: &[(&str, &str)]) -> AdmissionConfig {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        AdmissionConfig::parse(&|name| map.get(name).cloned())
    }

    #[test]
    fn an_unconfigured_replica_gets_every_default() {
        assert_eq!(
            parse(&[]),
            AdmissionConfig {
                max_inflight: 1024,
                per_workspace: 256,
                max_streams: 4096,
                streams_per_workspace: 1024,
            }
        );
    }

    /// The derived values follow what they are derived from, so one knob moves
    /// a replica's whole budget and the shares stay shares.
    #[test]
    fn derived_ceilings_follow_the_request_ceiling() {
        let cfg = parse(&[("OXY_MAX_INFLIGHT_REQUESTS", "2000")]);
        assert_eq!(cfg.per_workspace, 500);
        assert_eq!(cfg.max_streams, 8000);
        assert_eq!(cfg.streams_per_workspace, 2000);
    }

    #[test]
    fn a_small_ceiling_still_leaves_a_workspace_the_floor() {
        let cfg = parse(&[("OXY_MAX_INFLIGHT_REQUESTS", "100")]);
        assert_eq!(cfg.per_workspace, 64);
        assert_eq!(cfg.max_streams, 400);
        assert_eq!(cfg.streams_per_workspace, 100);
    }

    #[test]
    fn each_ceiling_is_taken_as_given_when_set() {
        let cfg = parse(&[
            ("OXY_MAX_INFLIGHT_REQUESTS", " 512 "),
            ("OXY_MAX_INFLIGHT_PER_WORKSPACE", "512"),
            ("OXY_MAX_INFLIGHT_STREAMS", "300"),
            ("OXY_MAX_INFLIGHT_STREAMS_PER_WORKSPACE", "10"),
        ]);
        assert_eq!(
            cfg,
            AdmissionConfig {
                max_inflight: 512,
                per_workspace: 512,
                max_streams: 300,
                streams_per_workspace: 10,
            }
        );
    }

    /// A ceiling of nothing sheds everything. No deployment means that, so it
    /// reads as unset, like any other value that is not a count.
    #[test]
    fn an_unusable_value_falls_back_rather_than_shedding_everything() {
        for bad in ["0", "", "lots", "-4", "3.5"] {
            let cfg = parse(&[
                ("OXY_MAX_INFLIGHT_REQUESTS", bad),
                ("OXY_MAX_INFLIGHT_STREAMS", bad),
            ]);
            assert_eq!(cfg, parse(&[]), "{bad:?} should fall back");
        }
    }
}
