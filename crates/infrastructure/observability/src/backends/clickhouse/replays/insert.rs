//! Writing the replay index: one row per stored chunk, its clicks, scrolls,
//! field visits and submits as parallel array columns.
//!
//! The insert names its columns (the client sends them with their types), so a
//! binary that predates a column leaves it at its default and a newer table
//! keeps taking an older binary's rows.

use clickhouse::Row;
use oxy_shared::errors::OxyError;
use serde::Serialize;

use super::super::ClickHouseObservabilityStorage;
use super::TABLE;
use crate::types::{CustomAppReplayChunkRecord, ReplayClick, ReplayField, ReplaySubmit};

#[derive(Debug, Serialize, Row)]
struct ChunkInsertRow {
    timestamp: i64,
    org_id: String,
    app_id: String,
    environment: String,
    build_id: String,
    recording_id: String,
    session_id: String,
    user_id: String,
    user_email: String,
    seq: u32,
    object_key: String,
    bytes: u32,
    events: u32,
    first_event_ms: i64,
    last_event_ms: i64,
    clicks: u32,
    rage_clicks: u32,
    errors: u32,
    network_errors: u32,
    navigations: u32,
    dead_clicks: u32,
    paths: Vec<String>,
    user_agent: String,
    viewport_width: u32,
    click_paths: Vec<String>,
    click_x: Vec<i32>,
    click_y: Vec<i32>,
    click_vw: Vec<u32>,
    click_dw: Vec<u32>,
    click_dh: Vec<u32>,
    click_el: Vec<String>,
    click_ms: Vec<i64>,
    click_sc: Vec<String>,
    scroll_paths: Vec<String>,
    scroll_depth: Vec<u8>,
    scroll_vw: Vec<u32>,
    ip: String,
    tags: Vec<String>,
    field_paths: Vec<String>,
    field_forms: Vec<String>,
    field_names: Vec<String>,
    field_ms: Vec<u32>,
    field_filled: Vec<u8>,
    field_at: Vec<i64>,
    submit_paths: Vec<String>,
    submit_forms: Vec<String>,
    hidden_ms: u32,
    visibility: u8,
    field_cont: Vec<u8>,
    form_done: Vec<u8>,
}

/// A chunk's clicks as the table's parallel `click_*` columns.
#[derive(Default)]
struct ClickColumns {
    paths: Vec<String>,
    x: Vec<i32>,
    y: Vec<i32>,
    vw: Vec<u32>,
    dw: Vec<u32>,
    dh: Vec<u32>,
    el: Vec<String>,
    ms: Vec<i64>,
    sc: Vec<String>,
}

fn click_columns(clicks: Vec<ReplayClick>) -> ClickColumns {
    let mut out = ClickColumns::default();
    for k in clicks {
        out.paths.push(k.path);
        out.x.push(k.x);
        out.y.push(k.y);
        out.vw.push(k.viewport_width);
        out.dw.push(k.doc_width);
        out.dh.push(k.doc_height);
        out.el.push(k.element);
        out.ms.push(k.ms);
        out.sc.push(k.scroller);
    }
    out
}

/// A chunk's field visits and submits as the `field_*` and `submit_*` columns.
#[derive(Default)]
struct FormColumns {
    paths: Vec<String>,
    forms: Vec<String>,
    names: Vec<String>,
    ms: Vec<u32>,
    filled: Vec<u8>,
    at: Vec<i64>,
    submit_paths: Vec<String>,
    submit_forms: Vec<String>,
    /// Parallel to `paths`: 1 for a visit that continues one a hidden page
    /// interrupted.
    cont: Vec<u8>,
    /// Parallel to `submit_paths`: 1 for a submit the app declared (`formDone`).
    done: Vec<u8>,
}

fn form_columns(fields: Vec<ReplayField>, submits: Vec<ReplaySubmit>) -> FormColumns {
    let mut out = FormColumns::default();
    for f in fields {
        out.paths.push(f.path);
        out.forms.push(f.form);
        out.names.push(f.field);
        out.ms.push(f.ms);
        out.filled.push(u8::from(f.filled));
        out.at.push(f.at);
        out.cont.push(u8::from(f.cont));
    }
    for s in submits {
        out.submit_paths.push(s.path);
        out.submit_forms.push(s.form);
        out.done.push(u8::from(s.done));
    }
    out
}

impl From<CustomAppReplayChunkRecord> for ChunkInsertRow {
    fn from(c: CustomAppReplayChunkRecord) -> Self {
        let clicks = click_columns(c.clicks_at);
        let forms = form_columns(c.fields, c.submits);
        Self {
            timestamp: c.timestamp_ms,
            org_id: c.org_id,
            app_id: c.app_id,
            environment: c.environment,
            build_id: c.build_id,
            recording_id: c.recording_id,
            session_id: c.session_id,
            user_id: c.user_id,
            user_email: c.user_email,
            seq: c.seq,
            object_key: c.object_key,
            bytes: c.bytes,
            events: c.events,
            first_event_ms: c.first_event_ms,
            last_event_ms: c.last_event_ms,
            clicks: c.clicks,
            rage_clicks: c.rage_clicks,
            errors: c.errors,
            network_errors: c.network_errors,
            navigations: c.navigations,
            dead_clicks: c.dead_clicks,
            paths: c.paths,
            user_agent: c.user_agent,
            viewport_width: c.viewport_width,
            click_paths: clicks.paths,
            click_x: clicks.x,
            click_y: clicks.y,
            click_vw: clicks.vw,
            click_dw: clicks.dw,
            click_dh: clicks.dh,
            click_el: clicks.el,
            click_ms: clicks.ms,
            click_sc: clicks.sc,
            scroll_paths: c.scrolls.iter().map(|k| k.path.clone()).collect(),
            scroll_depth: c.scrolls.iter().map(|k| k.depth).collect(),
            scroll_vw: c.scrolls.iter().map(|k| k.viewport_width).collect(),
            field_paths: forms.paths,
            field_forms: forms.forms,
            field_names: forms.names,
            field_ms: forms.ms,
            field_filled: forms.filled,
            field_at: forms.at,
            submit_paths: forms.submit_paths,
            submit_forms: forms.submit_forms,
            field_cont: forms.cont,
            form_done: forms.done,
            ip: c.ip,
            tags: c.tags,
            hidden_ms: c.hidden_ms,
            visibility: c.visibility,
        }
    }
}

pub(crate) async fn insert(
    storage: &ClickHouseObservabilityStorage,
    chunks: Vec<CustomAppReplayChunkRecord>,
) -> Result<(), OxyError> {
    if chunks.is_empty() {
        return Ok(());
    }
    let mut insert = storage
        .client()
        .insert::<ChunkInsertRow>(TABLE)
        .await
        .map_err(|e| OxyError::RuntimeError(format!("ClickHouse insert init failed: {e}")))?;
    for chunk in chunks {
        insert
            .write(&ChunkInsertRow::from(chunk))
            .await
            .map_err(|e| OxyError::RuntimeError(format!("ClickHouse {TABLE} write failed: {e}")))?;
    }
    insert
        .end()
        .await
        .map_err(|e| OxyError::RuntimeError(format!("ClickHouse {TABLE} insert failed: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::replay_visibility;

    fn chunk() -> CustomAppReplayChunkRecord {
        CustomAppReplayChunkRecord {
            timestamp_ms: 1,
            org_id: "o".into(),
            app_id: "a".into(),
            environment: String::new(),
            build_id: String::new(),
            recording_id: "r".into(),
            session_id: String::new(),
            user_id: String::new(),
            user_email: String::new(),
            seq: 0,
            object_key: "k".into(),
            bytes: 0,
            events: 0,
            first_event_ms: 0,
            last_event_ms: 0,
            clicks: 0,
            rage_clicks: 0,
            errors: 0,
            network_errors: 0,
            navigations: 0,
            dead_clicks: 0,
            paths: Vec::new(),
            user_agent: String::new(),
            viewport_width: 0,
            clicks_at: Vec::new(),
            scrolls: Vec::new(),
            ip: String::new(),
            tags: Vec::new(),
            fields: Vec::new(),
            submits: Vec::new(),
            hidden_ms: 0,
            visibility: replay_visibility::NONE,
        }
    }

    fn field(field: &str, cont: bool) -> ReplayField {
        ReplayField {
            path: "/log".into(),
            form: String::new(),
            field: field.into(),
            ms: 10,
            filled: true,
            at: 5,
            cont,
        }
    }

    /// The hidden time, the last visibility state, a continued visit and a
    /// declared submit reach their columns, the arrays parallel to the ones
    /// they describe.
    #[test]
    fn a_chunk_writes_its_hidden_time_and_how_its_forms_ended() {
        let mut c = chunk();
        c.hidden_ms = 40_000;
        c.visibility = replay_visibility::VISIBLE;
        c.fields = vec![field("Quantity", false), field("Quantity", true)];
        c.submits = vec![ReplaySubmit {
            path: "/log".into(),
            form: String::new(),
            done: true,
        }];
        let row = ChunkInsertRow::from(c);
        assert_eq!((row.hidden_ms, row.visibility), (40_000, 1));
        assert_eq!(row.field_cont, [0, 1]);
        assert_eq!(row.field_cont.len(), row.field_paths.len());
        assert_eq!(row.form_done, [1]);
        assert_eq!(row.form_done.len(), row.submit_paths.len());
    }

    /// The insert names its columns, so each must be one the table has, and
    /// it writes the four the session-insights fixes added.
    #[test]
    fn the_insert_names_only_columns_the_table_has() {
        let table = super::super::super::schema::CREATE_CUSTOM_APP_REPLAY_CHUNKS_TABLE;
        let named = <ChunkInsertRow as Row>::COLUMN_NAMES;
        for column in named {
            assert!(
                table.contains(&format!("\n    {column} ")),
                "`{column}` is not a column of the table"
            );
        }
        for column in ["hidden_ms", "visibility", "field_cont", "form_done"] {
            assert!(named.contains(&column), "the insert leaves out `{column}`");
        }
        assert_eq!(named.len(), 50);
    }
}
