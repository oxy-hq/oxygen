//! [`run`] end to end, against a fake store and a fake model: what a stored
//! note says it read (a window's `coverage`, a session's `extent`), and what a
//! privacy delete that ran while the model wrote leaves behind. The session
//! cases read their chunks back from the filesystem backend, through the same
//! `events_for_keys` a run uses.

use std::sync::{Arc, OnceLock};

use oxy_observability::{InsightNoteRecord, ObservabilityStore, ReplaySummary};
use serde_json::{Value, json};
use uuid::Uuid;

use super::{InsightModel, run};
use crate::insights_ai::task::{InsightsAiTask, Subject};

#[path = "run_fakes.rs"]
mod fakes;
use fakes::{FakeModel, FakeStore, Recording};

const APP: Uuid = Uuid::from_u128(2);
const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// When the window's newest session was active: an hour before the run reads
/// it, so well inside a 24-hour window. Fixed once per process.
fn newest_ms() -> i64 {
    static NEWEST: OnceLock<i64> = OnceLock::new();
    *NEWEST.get_or_init(|| now_ms() - HOUR)
}

fn task(subject: Subject) -> InsightsAiTask {
    InsightsAiTask {
        app_id: APP,
        app_slug: "store-ops".into(),
        org_id: Uuid::from_u128(1),
        workspace_id: Uuid::from_u128(3),
        base_path: "/customer-apps/acme/store-ops/".into(),
        environment: "production".into(),
        subject,
    }
}

fn digest() -> Subject {
    Subject::Digest {
        hours: 24,
        window: 0,
    }
}

fn ask() -> Subject {
    Subject::Ask {
        hours: 24,
        question: "Why do uploads fail?".into(),
        ask_id: Uuid::from_u128(9),
    }
}

fn session(rec: &Recording, chunks: u32) -> Subject {
    Subject::Session {
        recording_id: rec.id.clone(),
        chunks,
    }
}

fn started(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .expect("a time")
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

/// A session that began, and was last active, at `ms`.
fn listed(id: &str, ms: i64) -> ReplaySummary {
    ReplaySummary {
        recording_id: id.into(),
        started_at: started(ms),
        ended_at: started(ms),
        ..Default::default()
    }
}

/// `n` sessions, newest first and a second apart: `r0` is the newest.
fn window_of(n: usize) -> Vec<ReplaySummary> {
    (0..n)
        .map(|i| listed(&format!("r{i}"), newest_ms() - i as i64 * 1_000))
        .collect()
}

/// Two chunks whose events span 61 seconds.
fn two_chunks() -> Vec<Vec<Value>> {
    let opened = |ts: i64, screen: &str| {
        json!({ "type": 4, "timestamp": ts, "data": {
            "href": format!("https://acme.example/customer-apps/acme/store-ops/{screen}")
        } })
    };
    vec![
        vec![opened(1_000, "checklist")],
        vec![opened(62_000, "done")],
    ]
}

fn summary() -> FakeModel {
    FakeModel::answering(json!({ "summary": "Filled the checklist.", "notes": [] }))
}

fn headline() -> Value {
    json!({ "headline": "Uploads fail.", "findings": [{
        "title": "Uploads fail", "detail": "The button errors.", "screen": "checklist",
        "sessions": ["r1"]
    }] })
}

fn answered() -> Value {
    json!({ "answer": "The upload button errors.", "sessions": ["r1"] })
}

/// Run one task; what the run said, and every note it stored.
async fn ran(
    store: &Arc<FakeStore>,
    subject: Subject,
    model: &FakeModel,
) -> (String, Vec<InsightNoteRecord>) {
    let dyn_store: Arc<dyn ObservabilityStore> = store.clone();
    let said = run(&dyn_store, &task(subject), Ok(model as &dyn InsightModel))
        .await
        .expect("the run stores or skips its note");
    (said, store.notes())
}

fn body(note: &InsightNoteRecord) -> Value {
    serde_json::from_str(&note.body).expect("a note body is JSON")
}

/// #37: a window holding more sessions than are read is read to its newest
/// 200, and both the note and the model say it held more; a window of exactly
/// 200 says it was read whole.
#[tokio::test]
async fn a_window_past_the_cap_says_it_read_only_the_newest() {
    for (held, capped) in [(201, true), (200, false)] {
        let store = Arc::new(FakeStore::default());
        *store.sessions.lock().unwrap() = window_of(held);
        let model = FakeModel::answering(headline());
        let (_, notes) = ran(&store, digest(), &model).await;
        let [note] = notes.as_slice() else {
            panic!("one note for {held} sessions, got {}", notes.len())
        };
        assert_eq!(note.status, "done", "{held} sessions");
        let coverage = json!({
            "sessionsRead": 200,
            "capped": capped,
            "oldestMs": newest_ms() - 199_000,
            "errorsHours": 24,
        });
        assert_eq!(body(note)["coverage"], coverage, "{held} sessions");
        let told = &model.asked()[0];
        let says_capped = told.contains("The newest 200 sessions of the last 24 hours");
        assert_eq!(says_capped, capped, "{held} sessions: {told:.200}");
        assert!(told.contains("\nr199 |") && !told.contains("\nr200 |"));
    }
}

/// #38: a session note carries how far the recording had got: the chunks the
/// list counted when asked, and the time the stored events span. A task
/// queued before tasks carried the count stores the chunks it read.
#[tokio::test]
async fn a_session_note_carries_the_extent_it_read() {
    // The list counted 3; one was never indexed, so 2 are read.
    for (asked_about, extent_chunks) in [(3, 3), (0, 2)] {
        let store = Arc::new(FakeStore::default());
        let rec = Recording::stored(&store, APP, &two_chunks()).await;
        let model = summary();
        let (_, notes) = ran(&store, session(&rec, asked_about), &model).await;
        let [note] = notes.as_slice() else {
            panic!("one note, got {}", notes.len())
        };
        assert_eq!(note.status, "done");
        let extent = json!({ "chunks": extent_chunks, "durationMs": 61_000 });
        assert_eq!(body(note)["extent"], extent, "asked about {asked_about}");
        let told = &model.asked()[0];
        assert!(
            told.contains("0:00 opened") && told.contains("1:01 opened"),
            "both chunks were read from storage: {told}"
        );
    }
}

/// #34: a privacy delete ran while the model wrote about one recording. Its
/// chunks are gone when the run checks again, so no session note is stored.
#[tokio::test]
async fn a_recording_deleted_while_the_model_wrote_gets_no_note() {
    let store = Arc::new(FakeStore::default());
    let rec = Recording::stored(&store, APP, &two_chunks()).await;
    let (id, s) = (rec.id.clone(), store.clone());
    let model = summary().meanwhile(move || s.delete(&id));
    let (said, notes) = ran(&store, session(&rec, 2), &model).await;
    assert_eq!(model.asked().len(), 1, "the model answered first");
    assert!(notes.is_empty(), "no note about a deleted recording");
    assert_eq!(said, "session note not stored: the recording was deleted");
}

/// #34's control: nothing was deleted, or the recording only grew while the
/// model wrote. What was read is still there, so the note is stored.
#[tokio::test]
async fn a_recording_still_there_after_the_answer_gets_its_note() {
    for grows in [false, true] {
        let store = Arc::new(FakeStore::default());
        let rec = Recording::stored(&store, APP, &two_chunks()).await;
        let (id, s) = (rec.id.clone(), store.clone());
        let later = rec.keys[1].replace("00001.json.gz", "00002.json.gz");
        let model = summary().meanwhile(move || {
            if grows {
                s.grow(&id, &later);
            }
        });
        let (_, notes) = ran(&store, session(&rec, 2), &model).await;
        let [note] = notes.as_slice() else {
            panic!("one note (grew: {grows}), got {}", notes.len())
        };
        assert_eq!(
            (note.kind.as_str(), note.subject.as_str()),
            ("session", rec.id.as_str())
        );
        assert_eq!(
            (note.status.as_str(), note.model.as_str()),
            ("done", "fake-model")
        );
        assert_eq!(body(note)["summary"], "Filled the checklist.");
    }
}

/// #34: a session a digest or an answer read was deleted while the model
/// wrote. The note is stored as `failed`, citing nothing.
#[tokio::test]
async fn a_session_deleted_while_the_model_wrote_fails_the_window_note() {
    for (subject, answer) in [(digest(), headline()), (ask(), answered())] {
        let store = Arc::new(FakeStore::default());
        *store.sessions.lock().unwrap() = window_of(3);
        let s = store.clone();
        let model = FakeModel::answering(answer).meanwhile(move || s.delete("r1"));
        let (_, notes) = ran(&store, subject.clone(), &model).await;
        let [note] = notes.as_slice() else {
            panic!("one note, got {}", notes.len())
        };
        assert_eq!(model.asked().len(), 1, "the model answered first");
        assert_eq!((note.status.as_str(), note.model.as_str()), ("failed", ""));
        let body = body(note);
        let reason = body["reason"].as_str().unwrap_or_default();
        assert!(reason.contains("deleted"), "{subject:?}: {body}");
        for cited in ["findings", "sessions", "coverage"] {
            assert!(
                body.get(cited).is_none(),
                "{subject:?} cites nothing: {body}"
            );
        }
    }
}

/// #34's control: nothing the window read was deleted (a new session began
/// meanwhile, which is not a deletion), so the answer is stored with what it
/// cites.
#[tokio::test]
async fn a_window_with_nothing_deleted_stores_the_answer() {
    for (subject, answer, cites) in [
        (digest(), headline(), "/findings/0/sessions"),
        (ask(), answered(), "/sessions"),
    ] {
        let store = Arc::new(FakeStore::default());
        *store.sessions.lock().unwrap() = window_of(3);
        let s = store.clone();
        let model = FakeModel::answering(answer).meanwhile(move || {
            let begun = listed("r-new", now_ms() + 1_000);
            s.sessions.lock().unwrap().insert(0, begun);
        });
        let (_, notes) = ran(&store, subject.clone(), &model).await;
        let [note] = notes.as_slice() else {
            panic!("one note, got {}", notes.len())
        };
        assert_eq!(note.status, "done", "{subject:?}");
        let body = body(note);
        assert_eq!(
            body.pointer(cites),
            Some(&json!(["r1"])),
            "{subject:?}: {body}"
        );
        assert_eq!(body["coverage"]["sessionsRead"], 3);
    }
}

/// #34's control on a busy app: the run read 200 sessions, the oldest last
/// active two minutes inside the window's far edge. The model took ten
/// minutes, and 50 sessions began meanwhile. Nothing read was deleted: the
/// check looks an hour wider and past the newcomers, so the answer stands.
#[tokio::test]
async fn a_busy_window_that_moved_on_while_the_model_wrote_stores_the_answer() {
    let store = Arc::new(FakeStore::default());
    let mut sessions = window_of(200);
    sessions[199] = listed("r199", now_ms() - 24 * HOUR + 2 * MINUTE);
    *store.sessions.lock().unwrap() = sessions;
    let s = store.clone();
    let model = FakeModel::answering(headline()).meanwhile(move || {
        s.pass(10 * MINUTE);
        let begun = (0..50).map(|i| listed(&format!("new{i}"), now_ms() + 10 * MINUTE - i));
        s.sessions.lock().unwrap().extend(begun);
    });
    let (_, notes) = ran(&store, digest(), &model).await;
    let [note] = notes.as_slice() else {
        panic!("one note, got {}", notes.len())
    };
    assert!(model.asked()[0].contains("\nr199 |"), "r199 was read");
    assert_eq!(note.status, "done", "{}", note.body);
    assert_eq!(body(note)["coverage"]["sessionsRead"], 200);
}

/// #34: the check after the answer cannot be made (the index stopped
/// answering). It counts as a deletion: no session note, a failed window note.
#[tokio::test]
async fn a_check_that_cannot_be_made_counts_as_a_deletion() {
    let store = Arc::new(FakeStore::default());
    let rec = Recording::stored(&store, APP, &two_chunks()).await;
    let s = store.clone();
    let model = summary().meanwhile(move || s.stop_answering());
    let (said, notes) = ran(&store, session(&rec, 2), &model).await;
    assert_eq!(said, "session note not stored: the recording was deleted");
    assert!(notes.is_empty(), "no session note: {notes:?}");

    let store = Arc::new(FakeStore::default());
    *store.sessions.lock().unwrap() = window_of(3);
    let s = store.clone();
    let model = FakeModel::answering(headline()).meanwhile(move || s.stop_answering());
    let (_, notes) = ran(&store, digest(), &model).await;
    let [note] = notes.as_slice() else {
        panic!("one note, got {}", notes.len())
    };
    assert_eq!((note.status.as_str(), note.model.as_str()), ("failed", ""));
}
