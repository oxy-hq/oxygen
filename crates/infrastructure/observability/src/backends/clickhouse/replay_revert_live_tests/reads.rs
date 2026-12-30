//! The reads the console relies on, against a real ClickHouse, on the
//! harness of [`super`]: rows written as this binary and the one before it
//! write them, read back through the store.

use super::*;

/// A field visit as the binary before the change wrote it: no `field_cont`.
const OLD_NOTE_VISIT: [(&str, &str); 6] = [
    ("field_paths", "['/log']"),
    ("field_forms", "['']"),
    ("field_names", "['Note']"),
    ("field_ms", "[300]"),
    ("field_filled", "[0]"),
    ("field_at", "[2000]"),
];

/// Clicks as the binary before the change wrote them: one in the shell's
/// region on a tall page, one in the document, one on a fixed bar.
const OLD_CLICKS: [(&str, &str); 9] = [
    ("click_paths", "['/', '/', '/']"),
    ("click_x", "[1, 2, 3]"),
    ("click_y", "[1, 2, 3]"),
    ("click_vw", "[390, 390, 390]"),
    ("click_dw", "[390, 390, 390]"),
    ("click_dh", "[5000, 900, 800]"),
    ("click_el", "['li#row', 'a#home', 'nav#tabs']"),
    ("click_ms", "[500, 600, 700]"),
    ("click_sc", "['.oxy-shell__main', '', '@viewport']"),
];

fn forms_on(path: &str) -> FormQuery {
    FormQuery {
        org_id: ORG.into(),
        app_id: APP_ID.into(),
        hours: 24,
        path: path.into(),
        ..Default::default()
    }
}

/// A field's row as `(field, sessions, median ms, left blank, refilled, drop-offs)`.
type FieldUse<'a> = (&'a str, u64, u64, u64, u64, u64);

fn field_use(f: &FormFieldStats) -> FieldUse<'_> {
    let counts = (f.sessions, f.median_ms, f.left_blank, f.refilled);
    let (sessions, median, blank, refilled) = counts;
    (
        f.field.as_str(),
        sessions,
        median,
        blank,
        refilled,
        f.drop_offs,
    )
}

/// A screen with a submit signal (here `formDone`) says so; one without says
/// it cannot tell. A visit the page's hiding split in two is one visit, and an
/// older binary's rows (no `field_cont`) still read (#10, #41).
#[tokio::test]
async fn forms_know_a_saved_entry_and_one_visit_split_by_a_lock() {
    let Some((storage, database)) = booted().await else {
        return;
    };
    let mut saved = record("rec-saved", 0, 60_000);
    saved.fields = vec![
        field("/log", "Quantity", (400, false, 1_000), false),
        field("/log", "Quantity", (600, true, 5_000), true),
    ];
    saved.submits = vec![ReplaySubmit {
        path: "/log".into(),
        form: String::new(),
        done: true,
    }];
    let mut elsewhere = record("rec-elsewhere", 0, 60_000);
    elsewhere.fields = vec![field("/other", "Name", (100, true, 100), false)];
    insert(&storage, vec![saved, elsewhere]).await;
    old_binary_row(&storage, ("rec-old-binary", 0, 60), &OLD_NOTE_VISIT).await;

    let mut forms = storage.replay_forms(&forms_on("")).await.expect("forms");
    forms.sort_by(|a, b| a.path.cmp(&b.path));
    let seen: Vec<(&str, u64, u64, bool)> = forms
        .iter()
        .map(|f| (f.path.as_str(), f.started, f.submitted, f.submit_signal))
        .collect();
    assert_eq!(seen, [("/log", 2, 1, true), ("/other", 1, 0, false)]);
    let fields = storage.replay_form_fields(&forms_on("/log")).await;
    let used: Vec<FieldUse<'_>> = fields
        .as_deref()
        .expect("fields")
        .iter()
        .map(field_use)
        .collect();
    assert_eq!(
        used,
        [("Quantity", 1, 1_000, 0, 0, 0), ("Note", 1, 300, 1, 0, 1)]
    );
    on_default(&storage, &format!("DROP DATABASE `{database}`")).await;
}

/// The map says what it leaves out: clicks in other regions and on fixed bars
/// are counted, a fixed bar is never the drawn region even when it is the
/// busiest, an element's drawn share is its clicks in the region, and the
/// sample is the tallest page drawn (#9, #27).
#[tokio::test]
async fn the_heatmap_counts_what_it_does_not_draw() {
    let Some((storage, database)) = booted().await else {
        return;
    };
    let mut tapped = record("rec-tapped", 0, 60_000);
    tapped.clicks_at = vec![
        click(MAIN, "button#save", 3_000, 1_000),
        click(MAIN, "button#save", 3_000, 2_000),
        click(VIEWPORT_SCROLLER, "nav#tabs", 800, 2_100),
        click(VIEWPORT_SCROLLER, "nav#tabs", 800, 2_200),
        click(VIEWPORT_SCROLLER, "button#save", 800, 2_300),
    ];
    insert(&storage, vec![tapped]).await;
    old_binary_row(&storage, ("rec-old-binary", 0, 60), &OLD_CLICKS).await;

    let query = HeatmapQuery {
        org_id: ORG.into(),
        app_id: APP_ID.into(),
        hours: 24,
        path: "/".into(),
        ..Default::default()
    };
    let map = storage.heatmap(&query).await.expect("heatmap");
    assert_eq!(map.scroller, MAIN, "a fixed bar is never the drawn region");
    let counts = (map.total_clicks, map.drawn_clicks, map.viewport_clicks);
    assert_eq!(counts, (8, 3, 4));
    let region = |scroller: &str, clicks| HeatmapRegion {
        scroller: scroller.into(),
        clicks,
    };
    assert_eq!(map.regions, [region(MAIN, 3), region("", 1)]);
    assert_eq!(map.cells.iter().map(|c| c.count).sum::<u64>(), 3);
    let mut elements: Vec<(&str, u64, u64)> = map
        .elements
        .iter()
        .map(|e| (e.element.as_str(), e.clicks, e.drawn_clicks))
        .collect();
    elements.sort();
    let expected = [
        ("a#home", 1, 0),
        ("button#save", 3, 2),
        ("li#row", 1, 1),
        ("nav#tabs", 3, 0),
    ];
    assert_eq!(elements, expected);
    let sample = map.sample.expect("a sample");
    assert_eq!(
        (sample.recording_id.as_str(), sample.at_ms),
        ("rec-old-binary", 500)
    );
    on_default(&storage, &format!("DROP DATABASE `{database}`")).await;
}

/// A first live read and a replay pass no bound, so a page opened hours ago
/// still gets its seq 0, the one full snapshot; a poll's bound skips it (#19).
#[tokio::test]
async fn an_unbounded_chunk_read_starts_at_the_first_chunk() {
    let Some((storage, database)) = booted().await else {
        return;
    };
    let hour = 3_600_000;
    insert(
        &storage,
        vec![
            record("rec-long", 0, 4 * hour),
            record("rec-long", 1, 600_000),
        ],
    )
    .await;
    assert_eq!(seqs(&storage, None).await, [0, 1]);
    let three_hours_ago = chrono::Utc::now().timestamp_millis() - 3 * hour;
    assert_eq!(seqs(&storage, Some(three_hours_ago)).await, [1]);
    on_default(&storage, &format!("DROP DATABASE `{database}`")).await;
}

/// The digest panel asks for one window's digests: eleven newer 24-hour ones
/// do not crowd out a 30-day one (#36).
#[tokio::test]
async fn a_windows_digests_are_read_by_their_length() {
    let Some((storage, database)) = booted().await else {
        return;
    };
    let now = chrono::Utc::now().timestamp_millis();
    let note = |subject: String, ago_ms: i64| InsightNoteRecord {
        timestamp_ms: now - ago_ms,
        org_id: ORG.into(),
        app_id: APP_ID.into(),
        environment: "production".into(),
        kind: "digest".into(),
        subject,
        model: "m".into(),
        status: "done".into(),
        body: "{}".into(),
    };
    let mut notes = vec![note("2026-11-16-720h".into(), 7_200_000)];
    notes.extend((0..11).map(|i| note(format!("2026-12-16T{i:02}-24h"), i * 60_000)));
    for n in notes {
        storage.insert_insight_note(n).await.expect("note");
    }
    let read = |suffix: Option<&str>| InsightNoteQuery {
        app: APP,
        environment: "",
        kind: "digest",
        key: "",
        limit: 10,
        subject_suffix: suffix.map(str::to_string),
    };
    let month = storage.get_insight_notes(&read(Some("-720h"))).await;
    let month: Vec<String> = month
        .expect("notes")
        .into_iter()
        .map(|n| n.subject)
        .collect();
    assert_eq!(month, ["2026-11-16-720h"]);
    let any = storage.get_insight_notes(&read(None)).await.expect("notes");
    assert_eq!(any.len(), 10);
    on_default(&storage, &format!("DROP DATABASE `{database}`")).await;
}

/// A person who changes nothing sends no chunk, so a minute's window dropped
/// them from Live while they still had the page on screen. A page whose last
/// known state is on screen stays listed for fifteen minutes after its last
/// chunk, idle with how long, after every active person; hidden and gone
/// pages stay out, whatever the time, and so does a page quiet for longer.
#[tokio::test]
async fn live_keeps_a_quiet_page_on_screen_as_idle_for_fifteen_minutes() {
    let Some((storage, database)) = booted().await else {
        return;
    };
    let state = |rec: &str, seq, ago_ms, visibility| {
        let mut chunk = record(rec, seq, ago_ms);
        chunk.visibility = visibility;
        chunk
    };
    let (shown, hidden, none) = (
        replay_visibility::VISIBLE,
        replay_visibility::HIDDEN,
        replay_visibility::NONE,
    );
    let minute = 60_000;
    insert(
        &storage,
        vec![
            state("rec-active", 0, 10_000, none),
            state("rec-reading", 0, 4 * minute, none),
            // Back in view five minutes ago, after a long stretch hidden.
            state("rec-back", 0, 20 * minute, hidden),
            state("rec-back", 1, 5 * minute, shown),
            state("rec-hidden", 0, 6 * minute, none),
            state("rec-hidden", 1, 5 * minute, hidden),
            state("rec-long-gone", 0, 16 * minute, none),
        ],
    )
    .await;
    old_binary_row(&storage, ("rec-old-binary", 0, 180), &[]).await;

    let live = storage.live_replays(APP, "").await.expect("live");
    let seen: Vec<(&str, Option<u32>)> = live
        .iter()
        .map(|r| (r.recording_id.as_str(), r.idle_secs))
        .collect();
    let ids: Vec<&str> = seen.iter().map(|(id, _)| *id).collect();
    assert_eq!(
        ids,
        ["rec-active", "rec-old-binary", "rec-reading", "rec-back"],
        "{seen:?}"
    );
    assert_eq!(seen[0].1, None, "active: {seen:?}");
    let about = |idle: Option<u32>, secs: u32| idle.is_some_and(|s| s.abs_diff(secs) <= 15);
    assert!(about(seen[1].1, 180), "{seen:?}");
    assert!(about(seen[2].1, 240), "{seen:?}");
    assert!(about(seen[3].1, 300), "{seen:?}");
    on_default(&storage, &format!("DROP DATABASE `{database}`")).await;
}
