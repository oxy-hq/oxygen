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
}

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
}

/// A form submitted on a screen.
#[derive(Debug, Clone, PartialEq)]
pub struct ReplaySubmit {
    pub path: String,
    pub form: String,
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
    pub clicks: u64,
    pub sessions: u64,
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
}

/// A screen people clicked on, for choosing one to draw.
#[derive(Debug, Clone, PartialEq)]
pub struct HeatmapScreen {
    pub path: String,
    pub clicks: u64,
    pub sessions: u64,
}

/// Someone in the app now: a recording whose last chunk just arrived.
#[derive(Debug, Clone, PartialEq)]
pub struct LiveReplay {
    pub recording_id: String,
    pub user_id: String,
    pub user_email: String,
    pub started_at: String,
    pub last_seen_at: String,
    pub current_path: String,
    pub viewport_width: u32,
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
