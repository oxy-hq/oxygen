//! One recording as the session list shows it: its summary, and how much it is
//! worth watching ([`score_of`]).

use serde::Serialize;

use oxy_observability::ReplaySummary;

/// One recording in a list.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplaySummaryResponse {
    recording_id: String,
    session_id: String,
    user_id: String,
    user_email: String,
    environment: String,
    build_id: String,
    started_at: String,
    ended_at: String,
    duration_ms: u64,
    /// Of `duration_ms`, the time the page was in view
    /// ([`ReplaySummary::active_ms`]): a phone left on the counter with the app
    /// open is not use.
    active_ms: u64,
    chunks: u64,
    bytes: u64,
    events: u64,
    clicks: u64,
    rage_clicks: u64,
    errors: u64,
    network_errors: u64,
    navigations: u64,
    dead_clicks: u64,
    /// 0–100: how much this session is worth watching (`score`).
    score: u32,
    /// What the score is for, in a few words. Empty for a smooth session.
    reason: String,
    paths: Vec<String>,
    user_agent: String,
    viewport_width: u32,
    /// The address the page connected from; empty when none was recorded.
    ip: String,
    /// What the app tagged the session with, each `key=value`.
    tags: Vec<String>,
    /// The person's account name, so one with no email (a frontline worker)
    /// can be told apart; empty when the account has none. Set by
    /// [`super::people`] for a list, the recording the player opens and the
    /// live view's first read; a live poll's answer leaves it out.
    #[serde(skip_serializing_if = "Option::is_none")]
    user_name: Option<String>,
}

impl ReplaySummaryResponse {
    /// `s` with its person's account name.
    pub fn named(s: ReplaySummary, user_name: String) -> Self {
        Self {
            user_name: Some(user_name),
            ..s.into()
        }
    }
}

impl From<ReplaySummary> for ReplaySummaryResponse {
    fn from(s: ReplaySummary) -> Self {
        let (score, reason) = score_of(&s);
        let active_ms = s.active_ms();
        Self {
            recording_id: s.recording_id,
            session_id: s.session_id,
            user_id: s.user_id,
            user_email: s.user_email,
            environment: s.environment,
            build_id: s.build_id,
            started_at: s.started_at,
            ended_at: s.ended_at,
            duration_ms: s.duration_ms,
            active_ms,
            chunks: s.chunks,
            bytes: s.bytes,
            events: s.events,
            clicks: s.clicks,
            rage_clicks: s.rage_clicks,
            errors: s.errors,
            network_errors: s.network_errors,
            navigations: s.navigations,
            dead_clicks: s.dead_clicks,
            score,
            reason,
            paths: s.paths,
            user_agent: s.user_agent,
            viewport_width: s.viewport_width,
            ip: s.ip,
            tags: s.tags,
            user_name: None,
        }
    }
}

/// How much a session is worth watching, 0–100, and why: rage clicks weigh
/// most (someone fighting the app), then errors, failed requests and dead
/// clicks. The weights are a ranking, not a measurement; the list sorts by
/// them and the console says what each number is for. The reason names the
/// signal that weighs most, and on a tie the heavier kind.
pub fn score_of(s: &ReplaySummary) -> (u32, String) {
    let parts = [
        (s.rage_clicks, 25, "rage click", "rage clicks"),
        (s.errors, 15, "error", "errors"),
        (s.network_errors, 10, "failed request", "failed requests"),
        (s.dead_clicks, 8, "dead click", "dead clicks"),
    ];
    let score = parts
        .iter()
        .map(|(n, w, _, _)| n.saturating_mul(*w))
        .sum::<u64>()
        .min(100) as u32;
    let reason = parts
        .iter()
        .filter(|(n, ..)| *n > 0)
        .max_by_key(|(n, w, ..)| (n.saturating_mul(*w), *w))
        .map(|(n, _, one, many)| format!("{n} {}", if *n == 1 { one } else { many }))
        .unwrap_or_default();
    (score, reason)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_smooth_session_scores_zero_and_rage_outranks_the_rest() {
        assert_eq!(score_of(&ReplaySummary::default()), (0, String::new()));
        let s = ReplaySummary {
            rage_clicks: 1,
            errors: 1,
            dead_clicks: 2,
            ..Default::default()
        };
        assert_eq!(score_of(&s), (56, "1 rage click".to_string()));
        let many = ReplaySummary {
            errors: 9,
            ..Default::default()
        };
        assert_eq!(
            score_of(&many),
            (100, "9 errors".to_string()),
            "capped at 100"
        );
    }

    /// Two rage clicks and five failed requests weigh 50 each: the reason
    /// names the rage clicks, the heavier kind, whatever the order.
    #[test]
    fn a_tie_names_the_heavier_signal() {
        let tie = ReplaySummary {
            rage_clicks: 2,
            network_errors: 5,
            ..Default::default()
        };
        assert_eq!(score_of(&tie), (100, "2 rage clicks".to_string()));
        let errors_and_dead = ReplaySummary {
            errors: 8,
            dead_clicks: 15,
            ..Default::default()
        };
        assert_eq!(score_of(&errors_and_dead).1, "8 errors");
    }

    /// The row says how long the page was in view and, once named, whose
    /// account it was; an unnamed one (a live poll's) leaves the name out.
    #[test]
    fn a_row_carries_its_active_time_and_once_named_a_name() {
        let s = ReplaySummary {
            duration_ms: 53 * 60_000,
            hidden_ms: 27 * 60_000,
            ..Default::default()
        };
        let one = serde_json::to_value(ReplaySummaryResponse::from(s.clone())).unwrap();
        assert_eq!(one["activeMs"], 26 * 60_000);
        assert_eq!(one["durationMs"], 53 * 60_000);
        assert!(one.get("userName").is_none());
        let named = ReplaySummaryResponse::named(s, "Jadee Magana".into());
        let row = serde_json::to_value(named).unwrap();
        assert_eq!(row["userName"], "Jadee Magana");
    }
}
