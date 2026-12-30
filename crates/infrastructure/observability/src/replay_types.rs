//! The session-insights types: the replay index rows, what a session list,
//! a heatmap and a live read ask for and return, and the model's notes.
//!
//! Kept apart from `types.rs`, which holds the rest of the store's shapes, and
//! re-exported from it, so every caller keeps naming `oxy_observability::<Type>`.

/// One stored chunk of a session recording: the index row that makes the
/// chunk's bytes (in the asset bucket, `custom-app-replays/`) findable.
///
/// The bytes are never in ClickHouse. A row says where they are and what is in
/// them, counted at ingest, so a session list is one aggregate query rather
/// than a read of every recording.
#[derive(Debug, Clone)]
pub struct CustomAppReplayChunkRecord {
    pub timestamp_ms: i64,
    pub org_id: String,
    pub app_id: String,
    pub environment: String,
    pub build_id: String,
    /// One page load of the app: a reload starts a new recording.
    pub recording_id: String,
    /// The tracking session (the 30-minute cookie) the page load belongs to.
    pub session_id: String,
    pub user_id: String,
    pub user_email: String,
    pub seq: u32,
    pub object_key: String,
    /// Stored (gzipped) size.
    pub bytes: u32,
    pub events: u32,
    /// The first and last event's clock, from the page. Only ever subtracted
    /// from each other, so a wrong device clock skews nothing but itself.
    pub first_event_ms: i64,
    pub last_event_ms: i64,
    pub clicks: u32,
    pub rage_clicks: u32,
    pub errors: u32,
    pub network_errors: u32,
    pub navigations: u32,
    /// Clicks nothing on the page answered within a second.
    pub dead_clicks: u32,
    /// Screens seen in this chunk, in order, query strings dropped.
    pub paths: Vec<String>,
    pub user_agent: String,
    pub viewport_width: u32,
    /// Where this chunk's clicks landed, for heatmaps.
    pub clicks_at: Vec<ReplayClick>,
    /// How far down a screen each visit in this chunk got.
    pub scrolls: Vec<ReplayScroll>,
    /// The address the load balancer saw the page connect from
    /// (`oxy_shared::forwarded::client_ip`). Empty when no address was sent.
    pub ip: String,
    /// What the app said about the session (`window.oxyReplay.tag`), each as
    /// `key=value`.
    pub tags: Vec<String>,
    /// Form fields people left in this chunk, for form analytics.
    pub fields: Vec<ReplayField>,
    /// Forms submitted in this chunk.
    pub submits: Vec<ReplaySubmit>,
    /// Time the page was hidden, in ms: the `hiddenMs` this chunk's
    /// `oxy-visibility` `visible` and `gone` events carry. Each hidden stretch
    /// is counted once (a `gone` restarts the page's clock), so a recording's
    /// hidden time is the sum over its chunks.
    pub hidden_ms: u32,
    /// The state of this chunk's last `oxy-visibility` event, as
    /// [`replay_visibility`] numbers it; [`replay_visibility::NONE`] when it had none.
    pub visibility: u8,
}

/// What `custom_app_replay_chunks.visibility` holds: a chunk's last
/// `oxy-visibility` state. A recording is looked at unless its latest chunk that
/// says anything says [`HIDDEN`](replay_visibility::HIDDEN).
pub mod replay_visibility {
    /// The chunk held no `oxy-visibility` event (and every row written before
    /// the column existed).
    pub const NONE: u8 = 0;
    /// `visible`: the page came back into view.
    pub const VISIBLE: u8 = 1;
    /// `hidden` or `gone`: nobody is looking at the page.
    pub const HIDDEN: u8 = 2;
}

/// The `scroller` of a click on a `position: fixed` element: its x/y are the
/// viewport's, so it is counted (`HeatmapData::viewport_clicks`) but never
/// placed in a region or the document.
pub const VIEWPORT_SCROLLER: &str = "@viewport";

/// One visit to one form field: focused, then left. Never its value.
#[derive(Debug, Clone, PartialEq)]
pub struct ReplayField {
    pub path: String,
    /// The form's name as the recorder read it, or empty outside a `<form>`.
    pub form: String,
    pub field: String,
    /// Time from focus to leaving, in ms.
    pub ms: u32,
    /// Whether the field held something when it was left.
    pub filled: bool,
    /// The page's clock when it was left, for "the last field before leaving".
    pub at: i64,
    /// This visit continues one a hidden page interrupted (`cont: 1`): the same
    /// field, back in view. Part of the visit it continues, not a new one.
    pub cont: bool,
}

/// A form submitted on a screen.
#[derive(Debug, Clone, PartialEq)]
pub struct ReplaySubmit {
    pub path: String,
    pub form: String,
    /// The app said so (`window.oxyReplay.formDone`) rather than a DOM `submit`
    /// event: how an app that saves without a `<form>` reports completion.
    pub done: bool,
}

/// One click or tap, as a heatmap draws it.
#[derive(Debug, Clone, PartialEq)]
pub struct ReplayClick {
    pub path: String,
    pub x: i32,
    pub y: i32,
    pub viewport_width: u32,
    pub doc_width: u32,
    pub doc_height: u32,
    pub element: String,
    pub ms: i64,
    /// The region the click's x/y are inside of (a CSS selector), or empty for
    /// the document: an app in the SDK shell scrolls `.oxy-shell__main`.
    /// [`VIEWPORT_SCROLLER`] for a click on a fixed element.
    pub scroller: String,
}

/// How far down one screen one visit got, in percent.
#[derive(Debug, Clone, PartialEq)]
pub struct ReplayScroll {
    pub path: String,
    pub depth: u8,
    pub viewport_width: u32,
}

/// One recording, summed over its chunks.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ReplaySummary {
    pub recording_id: String,
    pub session_id: String,
    pub user_id: String,
    pub user_email: String,
    pub environment: String,
    pub build_id: String,
    pub started_at: String,
    pub ended_at: String,
    pub duration_ms: u64,
    pub chunks: u64,
    pub bytes: u64,
    pub events: u64,
    pub clicks: u64,
    pub rage_clicks: u64,
    pub errors: u64,
    pub network_errors: u64,
    pub navigations: u64,
    pub dead_clicks: u64,
    pub paths: Vec<String>,
    pub user_agent: String,
    pub viewport_width: u32,
    /// The address the page connected from, when one was recorded.
    pub ip: String,
    /// Every `key=value` the app tagged the session with.
    pub tags: Vec<String>,
    /// Of `duration_ms`, the time the page was hidden: the sum of its chunks'
    /// `hidden_ms`. Zero for chunks recorded before hiding was recorded.
    pub hidden_ms: u64,
}

impl ReplaySummary {
    /// The time someone could see the page: the duration less the hidden time.
    /// The two come from different clocks (event times, the page's hide timer),
    /// so a hidden time past the duration reads as no active time, never less.
    pub fn active_ms(&self) -> u64 {
        self.duration_ms.saturating_sub(self.hidden_ms)
    }
}

/// What one session list asks for.
#[derive(Debug, Clone, Default)]
pub struct ReplayQuery {
    pub org_id: String,
    pub app_id: String,
    /// Empty means production.
    pub environment: String,
    pub hours: u32,
    pub limit: u32,
    /// Empty means every viewer. Bound, never interpolated.
    pub user_id: String,
    /// Empty means every recording. Bound, never interpolated.
    pub recording_id: String,
    /// Only recordings that reached this screen. Bound.
    pub path: String,
    /// Only recordings made at this viewport band.
    pub band: DeviceBand,
    /// Only recordings of this build (its row id). Bound.
    pub build_id: String,
    /// Only recordings tagged with this `key=value`. Bound.
    pub tag: String,
    /// Only recordings someone had trouble in: a rage click, an error, a failed
    /// request or a dead click (the console's `hasProblems`). Applied before
    /// `limit`, so a capped list still finds an older one.
    pub problems: bool,
}

/// One value a session list can be narrowed to, and how many recordings have it.
#[derive(Debug, Clone, PartialEq)]
pub struct ReplayFacet {
    pub value: String,
    /// How the value reads: a person's email for a user id, else the value.
    pub label: String,
    pub sessions: u64,
}

/// What a session list can be narrowed by, over one window.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ReplayFacets {
    pub people: Vec<ReplayFacet>,
    pub screens: Vec<ReplayFacet>,
    pub devices: Vec<ReplayFacet>,
    pub versions: Vec<ReplayFacet>,
    pub tags: Vec<ReplayFacet>,
}

/// What one form-analytics read asks for. `path` and `form` are bound.
#[derive(Debug, Clone, Default)]
pub struct FormQuery {
    pub org_id: String,
    pub app_id: String,
    pub environment: String,
    pub hours: u32,
    pub path: String,
    pub form: String,
}

/// A form people used: how many sessions started it and how many submitted it.
#[derive(Debug, Clone, PartialEq)]
pub struct FormSummary {
    pub path: String,
    pub form: String,
    pub started: u64,
    pub submitted: u64,
    /// Whether anything on this screen said a form was done over the window (a
    /// `submit` event or `formDone`, for any form). Without it, `submitted` of
    /// zero means "cannot tell", not "nobody finished".
    pub submit_signal: bool,
}

/// How one field of a form was used.
#[derive(Debug, Clone, PartialEq)]
pub struct FormFieldStats {
    pub field: String,
    /// Sessions that focused it.
    pub sessions: u64,
    /// Median time spent in it per session, in ms.
    pub median_ms: u64,
    /// Sessions that left it empty the last time they left it.
    pub left_blank: u64,
    /// Sessions that came back to it after leaving it.
    pub refilled: u64,
    /// Sessions that never submitted and left the form from this field.
    pub drop_offs: u64,
    /// Where people reach it, as the median ms after their first field.
    pub reached_ms: u64,
}

/// Where one chunk's bytes are, and when its index row landed.
#[derive(Debug, Clone, PartialEq)]
pub struct ReplayChunkRef {
    pub seq: u32,
    pub object_key: String,
    /// When the server indexed the chunk (Unix ms, the server's clock): how a
    /// live read tells a chunk still on its way from one that never came.
    pub landed_ms: i64,
}

/// The viewport widths a heatmap is drawn for: a responsive page lays out
/// differently in each, so clicks from one are not drawn over another.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DeviceBand {
    #[default]
    Any,
    /// Under 600 px.
    Phone,
    /// 600 to 1199 px.
    Tablet,
    /// 1200 px and wider.
    Desk,
}

/// What one heatmap read asks for. `path` is bound, never interpolated.
#[derive(Debug, Clone, Default)]
pub struct HeatmapQuery {
    pub org_id: String,
    pub app_id: String,
    pub environment: String,
    pub hours: u32,
    pub path: String,
    pub band: DeviceBand,
}

/// One cell of a click grid: `x` in hundredths of the page's width, `y` in
/// rows of `HeatmapData::row_px`.
#[derive(Debug, Clone, PartialEq)]
pub struct HeatmapCell {
    pub x: i64,
    pub y: i64,
    pub count: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HeatmapElement {
    pub element: String,
    /// Clicks on it in every region.
    pub clicks: u64,
    pub sessions: u64,
    /// Of `clicks`, those in the drawn region (`HeatmapData::scroller`): fewer
    /// means part of it is not on the map.
    pub drawn_clicks: u64,
}

/// A region of the screen people clicked in, and how many clicks it had.
#[derive(Debug, Clone, PartialEq)]
pub struct HeatmapRegion {
    /// A CSS selector, or empty for the document.
    pub scroller: String,
    pub clicks: u64,
}

/// A recent recording that clicked on the screen: what the console draws the
/// page from.
#[derive(Debug, Clone, PartialEq)]
pub struct HeatmapSample {
    pub recording_id: String,
    pub at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct HeatmapData {
    pub columns: u32,
    pub row_px: u32,
    pub cells: Vec<HeatmapCell>,
    pub elements: Vec<HeatmapElement>,
    pub scroll_reports: u64,
    /// Share of visits that got past each tenth of the page (10 values).
    pub scroll_reach: Vec<f64>,
    pub sample: Option<HeatmapSample>,
    /// The region the cells are placed in (a CSS selector), or empty for the
    /// document: the screen's most-clicked scroller. Cells are its clicks only,
    /// since a region's coordinates and the document's do not mix.
    pub scroller: String,
    /// Clicks on the screen over the window, in every region and on fixed bars.
    pub total_clicks: u64,
    /// Of `total_clicks`, the ones in `scroller`: what the cells sum to.
    pub drawn_clicks: u64,
    /// Of `total_clicks`, the ones on fixed elements ([`VIEWPORT_SCROLLER`]),
    /// which have no place on the page.
    pub viewport_clicks: u64,
    /// The most-clicked regions, busiest first (at most five), `scroller`
    /// among them. Fixed-element clicks are not a region.
    pub regions: Vec<HeatmapRegion>,
}

/// A screen people clicked on, for choosing one to draw.
#[derive(Debug, Clone, PartialEq)]
pub struct HeatmapScreen {
    pub path: String,
    pub clicks: u64,
    pub sessions: u64,
}

/// Someone in the app now: a recording whose page is on screen and whose last
/// chunk arrived lately (active), or a while ago with nothing since (idle).
#[derive(Debug, Clone, PartialEq)]
pub struct LiveReplay {
    pub recording_id: String,
    pub user_id: String,
    pub user_email: String,
    pub started_at: String,
    pub last_seen_at: String,
    pub current_path: String,
    pub viewport_width: u32,
    /// `None` while the person is active; otherwise how many seconds since
    /// their last chunk. The recorder sends nothing while nothing changes, so
    /// someone reading a screen is idle, not gone.
    pub idle_secs: Option<u32>,
}

/// A model-written insight to store: a session's notes, a digest, an answer.
#[derive(Debug, Clone)]
pub struct InsightNoteRecord {
    pub timestamp_ms: i64,
    pub org_id: String,
    pub app_id: String,
    pub environment: String,
    /// `session`, `digest` or `ask`.
    pub kind: String,
    /// The recording id, the digest window or the question's id.
    pub subject: String,
    pub model: String,
    /// `done`, `failed` or `skipped`.
    pub status: String,
    /// JSON.
    pub body: String,
}

/// A stored insight, as read back.
#[derive(Debug, Clone, PartialEq)]
pub struct InsightNote {
    pub kind: String,
    pub subject: String,
    pub created_at: String,
    pub model: String,
    pub status: String,
    pub body: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn summary(duration_ms: u64, hidden_ms: u64) -> ReplaySummary {
        ReplaySummary {
            duration_ms,
            hidden_ms,
            ..Default::default()
        }
    }

    /// A phone left on the counter: 53 minutes of recording, 27 of them hidden,
    /// is 26 minutes of use.
    #[test]
    fn active_time_is_the_duration_less_the_hidden_time() {
        assert_eq!(summary(53 * 60_000, 27 * 60_000).active_ms(), 26 * 60_000);
        assert_eq!(summary(90_000, 0).active_ms(), 90_000);
    }

    /// The hide timer and the event clock disagree by a little; that never
    /// turns into a huge unsigned number.
    #[test]
    fn hidden_time_past_the_duration_is_no_active_time() {
        assert_eq!(summary(1_000, 1_500).active_ms(), 0);
    }

    /// Wire and column values other code matches on: the recorder sends
    /// `sc: "@viewport"`, and `custom_app_replay_chunks.visibility` stores 0, 1
    /// and 2 in rows other binaries read. Named from the crate root, the path
    /// the store's callers use.
    #[test]
    fn the_shared_values_match_the_recorder_and_the_column() {
        assert_eq!(crate::VIEWPORT_SCROLLER, "@viewport");
        assert_eq!(
            [
                crate::replay_visibility::NONE,
                crate::replay_visibility::VISIBLE,
                crate::replay_visibility::HIDDEN,
            ],
            [0, 1, 2]
        );
    }
}
