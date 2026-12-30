//! The live view, read from the session-replay index: the recordings whose
//! newest chunk arrived lately, less the pages nobody is looking at.
//!
//! **Active and idle.** The recorder sends a chunk only when the page changed
//! (its five-second flush skips an empty buffer), so a person reading a screen
//! sends nothing, and "a chunk in the last minute" alone dropped them from the
//! list after a minute. Live keeps a page whose last known state is on screen
//! for [`LIVE_IDLE_SECS`] after its last chunk: **active** while a chunk came
//! in the last [`LIVE_ACTIVE_SECS`], **idle** after, with how long
//! ([`LiveReplay::idle_secs`]). Nothing new is sent to say "still here".
//!
//! **Hidden and gone pages are left out**, whatever the time. A
//! hidden page still sends a chunk when its buffer fills, so "a chunk just
//! arrived" alone listed a phone left on the counter as someone in the app. A
//! chunk's `visibility` column holds its last `oxy-visibility` state, and a
//! page counts as hidden when the latest chunk that holds one, in the page's
//! own order (`seq`, not the order chunks landed in, which a retry can turn
//! around), says so (`hidden` and `gone` alike). Chunks with no state, and
//! rows an older binary wrote, say nothing.
//!
//! The recordings with a chunk in the last [`LIVE_IDLE_SECS`] are found first,
//! and only they are read over [`LIVE_LOOKBACK_DAYS`]: a tab hidden overnight
//! still sends a full buffer now and then, and the chunk that said it went
//! hidden may be many hours old.

use clickhouse::Row;
use oxy_shared::errors::OxyError;
use serde::Deserialize;

use super::ClickHouseObservabilityStorage;
use super::custom_apps::escape_sql_literal;
use super::replay_heatmap::failed;
use super::replays::TABLE;
use crate::types::{LiveReplay, replay_visibility};

/// A recording whose last chunk arrived within this is someone using the app
/// now (active). Chunks come every 5 s while the page changes and the index
/// is written every 15 s, so anything tighter would flicker people between
/// active and idle.
const LIVE_ACTIVE_SECS: u32 = 60;

/// How long after its last chunk a page still on screen stays listed, idle.
/// Past this a page that said nothing is taken to be gone (a closed laptop, a
/// dropped connection, a browser that died without a word).
const LIVE_IDLE_SECS: u32 = 15 * 60;

/// How far back a live recording's chunks are read for its last visibility
/// state, its start and its screen. A page that has sent nothing for longer
/// than this is not in the app, whatever it last said.
const LIVE_LOOKBACK_DAYS: u32 = 7;

pub(super) fn live_sql(org_id: &str, app_id: &str, environment: &str) -> String {
    let env = if environment.is_empty() {
        "production"
    } else {
        environment
    };
    let scope = format!(
        "org_id = '{org}' AND app_id = '{app}' AND environment = '{env}'",
        org = escape_sql_literal(org_id),
        app = escape_sql_literal(app_id),
        env = escape_sql_literal(env),
    );
    format!(
        "SELECT recording_id, any(user_id) AS user_id, any(user_email) AS user_email, \
         {started} AS started_at, {last} AS last_seen_at, \
         argMaxIf(paths[-1], seq, length(paths) > 0) AS current_path, \
         max(viewport_width) AS viewport_width, \
         toUInt32(greatest(0, dateDiff('second', max(timestamp), now()))) AS quiet_secs \
         FROM {TABLE} \
         WHERE {scope} AND timestamp >= now() - INTERVAL {LIVE_LOOKBACK_DAYS} DAY \
         AND recording_id IN (SELECT recording_id FROM {TABLE} WHERE {scope} \
         AND timestamp >= now() - INTERVAL {LIVE_IDLE_SECS} SECOND) \
         GROUP BY recording_id \
         HAVING argMaxIf(visibility, seq, visibility != {none}) != {hidden} \
         ORDER BY max(timestamp) DESC LIMIT 200",
        started = super::iso_utc("min(timestamp)"),
        last = super::iso_utc("max(timestamp)"),
        none = replay_visibility::NONE,
        hidden = replay_visibility::HIDDEN,
    )
}

#[derive(Debug, Deserialize, Row)]
struct LiveRow {
    recording_id: String,
    user_id: String,
    user_email: String,
    started_at: String,
    last_seen_at: String,
    current_path: String,
    viewport_width: u32,
    /// Seconds since the recording's last chunk, by ClickHouse's clock.
    quiet_secs: u32,
}

/// How long a listed person has been idle, or `None` while they are active.
fn idle_secs(quiet_secs: u32) -> Option<u32> {
    (quiet_secs >= LIVE_ACTIVE_SECS).then_some(quiet_secs)
}

pub(super) async fn live(
    storage: &ClickHouseObservabilityStorage,
    org_id: &str,
    app_id: &str,
    environment: &str,
) -> Result<Vec<LiveReplay>, OxyError> {
    let rows = storage
        .read_client()
        .query(&live_sql(org_id, app_id, environment))
        .fetch_all::<LiveRow>()
        .await
        .map_err(failed("live"))?;
    Ok(rows
        .into_iter()
        .map(|r| LiveReplay {
            recording_id: r.recording_id,
            user_id: r.user_id,
            user_email: r.user_email,
            started_at: r.started_at,
            last_seen_at: r.last_seen_at,
            current_path: r.current_path,
            viewport_width: r.viewport_width,
            idle_secs: idle_secs(r.quiet_secs),
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A person who changes nothing sends no chunk: a minute's window dropped
    /// them from Live while they were still looking at the page. A page is
    /// listed for fifteen minutes after its last chunk.
    #[test]
    fn live_lists_a_page_with_a_chunk_in_the_last_fifteen_minutes() {
        let sql = live_sql("o", "a", "");
        assert!(
            sql.contains(
                "AND recording_id IN (SELECT recording_id FROM custom_app_replay_chunks WHERE \
                 org_id = 'o' AND app_id = 'a' AND environment = 'production' \
                 AND timestamp >= now() - INTERVAL 900 SECOND)"
            ),
            "{sql}"
        );
        assert!(!sql.contains("INTERVAL 60 SECOND"), "{sql}");
    }

    /// Active while a chunk came in the last minute, idle (with how long)
    /// after; the newest first, so every active person sorts before every
    /// idle one.
    #[test]
    fn a_person_quiet_for_a_minute_is_idle_and_sorts_after_the_active() {
        assert_eq!(idle_secs(0), None);
        assert_eq!(idle_secs(59), None);
        assert_eq!(idle_secs(60), Some(60));
        assert_eq!(idle_secs(240), Some(240));
        let sql = live_sql("o", "a", "");
        assert!(
            sql.contains(
                "toUInt32(greatest(0, dateDiff('second', max(timestamp), now()))) AS quiet_secs"
            ),
            "{sql}"
        );
        assert!(
            sql.ends_with("ORDER BY max(timestamp) DESC LIMIT 200"),
            "{sql}"
        );
    }

    /// A page hidden more than six hours ago, which a full buffer sent while
    /// hidden brings back into the last minute, is still read as hidden.
    #[test]
    fn a_live_recording_is_read_back_past_a_long_hidden_stretch() {
        let sql = live_sql("o", "a", "");
        assert!(
            sql.contains("AND timestamp >= now() - INTERVAL 7 DAY"),
            "{sql}"
        );
        assert!(!sql.contains("6 HOUR"), "{sql}");
    }

    /// A page whose last stated visibility is hidden is not someone in the
    /// app, whatever chunk without a state came after (#11).
    #[test]
    fn live_leaves_out_a_page_last_seen_hidden() {
        let sql = live_sql("o", "a", "");
        assert!(
            sql.contains("HAVING argMaxIf(visibility, seq, visibility != 0) != 2 ORDER BY"),
            "{sql}"
        );
    }
}
