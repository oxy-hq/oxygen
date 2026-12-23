//! The console's mail list, through its routes: every message with what became
//! of it, found by state and by words, opened as plain text, its files given out
//! only when they are safe to, and the function run on it again.

use std::sync::Arc;

use axum::Json;
use axum::body::to_bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use entity::apps;
use oxy_custom_apps::storage::{held_mail, mail_deletions, mail_log};
use oxy_custom_apps_runtime::mail_intake::{MailIntake, MailOutcome, Verdict, Verdicts};
use oxy_server::custom_apps_operate_door::mail::{
    self, Filter, Found, MailCounts, MailDetail, MessageState, Search, Tally,
};
use oxy_surface_core::custom_app_environment::AppEnvironment;
use sea_orm::{ConnectionTrait, DatabaseConnection};
use uuid::Uuid;

use crate::custom_app_functions_fixture::Tenant;
use crate::mail_in::{deliver, deliver_as, message, passing, set_paused};
use crate::mail_senders::{person, staged_app, staging};

pub(crate) type Refused = (StatusCode, &'static str);

pub(crate) fn intake() -> State<Arc<dyn MailIntake>> {
    State(crate::operate_state().mail_intake)
}

pub(crate) async fn search(t: &Tenant, app: Uuid, body: Search) -> Found {
    let Json(found) = mail::search_messages((Path(app), staging()), person(t), None, Json(body))
        .await
        .expect("search");
    found
}

pub(crate) async fn all(t: &Tenant, app: Uuid) -> Found {
    search(t, app, Search::default()).await
}

/// The subjects and states listed for `state`.
pub(crate) async fn listed(t: &Tenant, app: Uuid, state: Filter) -> Vec<(String, MessageState)> {
    let body = Search {
        state: Some(state),
        ..Search::default()
    };
    let found = search(t, app, body).await.messages;
    found.into_iter().map(|m| (m.subject, m.state)).collect()
}

pub(crate) async fn open(t: &Tenant, app: Uuid, id: &str) -> Result<MailDetail, Refused> {
    let path = Path((app, id.to_string()));
    mail::open_message(intake(), (path, staging()), person(t), None)
        .await
        .map(|Json(detail)| detail)
        .map_err(|e| (e.status, e.code))
}

pub(crate) async fn download(
    t: &Tenant,
    app: Uuid,
    id: &str,
    n: usize,
) -> Result<Vec<u8>, Refused> {
    let path = Path((app, id.to_string(), n));
    let response = mail::download_attachment(intake(), (path, staging()), person(t), None)
        .await
        .map_err(|e| (e.status, e.code))?
        .into_response();
    let header = |name: &str| response.headers()[name].to_str().unwrap().to_string();
    assert_eq!(header("content-type"), "application/octet-stream");
    assert_eq!(header("content-disposition"), "attachment");
    assert_eq!(header("x-content-type-options"), "nosniff");
    Ok(to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap()
        .to_vec())
}

pub(crate) async fn run_again(t: &Tenant, app: Uuid, id: &str) -> Result<Option<String>, Refused> {
    let path = Path((app, id.to_string()));
    mail::run_message(intake(), (path, staging()), person(t), None)
        .await
        .map(|Json(answer)| answer.run_id)
        .map_err(|e| (e.status, e.code))
}

pub(crate) async fn execute(db: &DatabaseConnection, sql: &str) -> u64 {
    let done = db.execute_unprepared(sql).await.expect("execute");
    done.rows_affected()
}

/// The run ends as `status`, as the worker writes it.
pub(crate) async fn finish(db: &DatabaseConnection, run_id: &str, status: &str) {
    let run = format!(
        "UPDATE agentic_runs SET task_status = '{status}', error_message = \
         CASE WHEN '{status}' = 'failed' THEN 'no such supplier' END WHERE id = '{run_id}'"
    );
    assert_eq!(execute(db, &run).await, 1);
    let task = format!(
        "UPDATE agentic_task_queue SET queue_status = 'completed' WHERE task_id = '{run_id}'"
    );
    assert_eq!(execute(db, &task).await, 1);
}

pub(crate) async fn send(t: &Tenant, app: &apps::Model, from: &str, subject: &str) -> MailOutcome {
    let raw = message(from, subject);
    deliver(&t.db, app, &raw, (passing(), Some(subject))).await
}

pub(crate) fn ids(outcome: &MailOutcome) -> (String, String) {
    let id = outcome.id().expect("a mail id").to_string();
    (id, outcome.run_id().unwrap_or_default().to_string())
}

/// One message in each state; the failed one's mail id and run id.
async fn one_of_each(t: &Tenant, app: &apps::Model) -> (String, String) {
    send(t, app, "stranger@evil.test", "Waiting").await;
    let done = ids(&send(t, app, "pat@costco.com", "Saved").await);
    finish(&t.db, &done.1, "done").await;
    send(t, app, "pat@costco.com", "Going").await;
    let failed = ids(&send(t, app, "pat@costco.com", "Broken").await);
    finish(&t.db, &failed.1, "failed").await;
    let virus = Verdicts {
        virus: Verdict::Fail,
        ..passing()
    };
    let raw = message("pat@costco.com", "Virus");
    deliver(&t.db, app, &raw, (virus, Some("Virus"))).await;
    deliver(&t.db, app, b"\x00\x01", (passing(), Some("noise"))).await;
    failed
}

#[tokio::test]
async fn every_message_is_listed_with_what_became_of_it() {
    let (t, app) = staged_app("mail-page-states").await;
    one_of_each(&t, &app).await;

    let everything = all(&t, app.id).await;
    assert_eq!(everything.messages.len(), 6, "{everything:?}");
    assert_eq!((everything.next, everything.searched_to), (None, None));

    let held = listed(&t, app.id, Filter::Held).await;
    assert_eq!(held, [("Waiting".to_string(), MessageState::Held)]);
    let failed = listed(&t, app.id, Filter::Failed).await;
    assert_eq!(failed, [("Broken".to_string(), MessageState::Failed)]);
    let mut delivered = listed(&t, app.id, Filter::Delivered).await;
    delivered.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        delivered,
        [
            ("Going".to_string(), MessageState::Running),
            ("Saved".to_string(), MessageState::Delivered)
        ]
    );
    let rejected = Search {
        state: Some(Filter::Rejected),
        ..Search::default()
    };
    let mut reasons: Vec<Option<String>> = search(&t, app.id, rejected)
        .await
        .messages
        .into_iter()
        .map(|m| m.reason)
        .collect();
    reasons.sort();
    assert_eq!(reasons, [Some("unreadable".into()), Some("virus".into())]);

    let path = (Path(app.id), staging());
    let Json(counts) = mail::count_messages(path, person(&t), None).await.unwrap();
    let tally = Tally {
        received: 6,
        held: 1,
        rejected: 2,
        failed: 1,
    };
    let expected = MailCounts {
        day: tally,
        week: tally,
        capped: false,
    };
    assert_eq!(counts, expected);
    // Another app's list is its own.
    let other = crate::mail_in::mailed_app(&t, "mail-page-other").await;
    assert!(all(&t, other.id).await.messages.is_empty());
}

#[tokio::test]
async fn a_repeat_is_listed_once_and_a_paused_app_is_listed_as_held() {
    let (t, app) = staged_app("mail-page-once").await;
    for _ in 0..2 {
        send(&t, &app, "pat@costco.com", "Invoice").await;
    }
    set_paused(&t.db, app.id, true).await;
    let raw = message("pat@costco.com", "While paused");
    deliver_as(&t.db, &app, &raw, (passing(), Some("p")), true).await;
    // A test delivery hears `paused` and nothing is kept, so nothing is listed.
    deliver(&t.db, &app, &raw, (passing(), Some("t"))).await;
    let messages = all(&t, app.id).await.messages;
    assert_eq!(messages.len(), 2, "{messages:?}");
    let paused = messages.iter().find(|m| m.state == MessageState::Held);
    assert_eq!(paused.unwrap().reason.as_deref(), Some("paused"));
}

#[tokio::test]
async fn a_search_reads_senders_and_subjects_and_pages_without_a_gap() {
    let (t, app) = staged_app("mail-page-search").await;
    for n in 0..5 {
        send(&t, &app, "pat@costco.com", &format!("Invoice {n}")).await;
    }
    send(&t, &app, "stranger@evil.test", "Hello").await;
    let asked = |q: &str| Search {
        q: Some(q.to_string()),
        ..Search::default()
    };
    assert_eq!(search(&t, app.id, asked("INVOICE")).await.messages.len(), 5);
    assert_eq!(search(&t, app.id, asked("evil")).await.messages.len(), 1);
    assert_eq!(search(&t, app.id, asked("pat")).await.messages.len(), 6);
    assert!(
        search(&t, app.id, asked("nothing"))
            .await
            .messages
            .is_empty()
    );

    let mut seen = Vec::new();
    let mut cursor = None;
    loop {
        let body = Search {
            q: Some("invoice".into()),
            cursor: cursor.take(),
            limit: Some(2),
            ..Search::default()
        };
        let found = search(&t, app.id, body).await;
        assert!(found.messages.len() <= 2);
        seen.extend(found.messages.into_iter().map(|m| m.id));
        assert_eq!(found.next.is_some(), found.searched_to.is_some());
        match found.next {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    // All five arrived in the same millisecond, the hardest page boundary there is.
    assert_eq!(seen.len(), 5);
    seen.sort();
    seen.dedup();
    assert_eq!(seen.len(), 5, "none twice");
}

#[tokio::test]
async fn mail_held_before_there_was_a_list_can_still_be_found_and_read() {
    let (t, app) = staged_app("mail-page-before").await;
    let (id, _) = ids(&send(&t, &app, "stranger@evil.test", "Old").await);
    // As an older server left it.
    let logged = mail_log::prefix(app.id, &AppEnvironment::Staging);
    let root = std::path::PathBuf::from(std::env::var("OXY_STATE_DIR").unwrap());
    let folder = find_folder(&root, logged.trim_end_matches('/')).expect("the log's folder");
    std::fs::remove_dir_all(folder).unwrap();

    assert!(all(&t, app.id).await.messages.is_empty());
    let held = listed(&t, app.id, Filter::Held).await;
    assert_eq!(held, [("Old".to_string(), MessageState::Held)]);
    let detail = open(&t, app.id, &id).await.unwrap();
    assert_eq!(detail.message.state, MessageState::Held);
    assert_eq!(detail.text.as_deref(), Some("Please find the invoice."));
}

/// Wherever under the state directory the object store keeps `suffix`.
pub(crate) fn find_folder(root: &std::path::Path, suffix: &str) -> Option<std::path::PathBuf> {
    if root.ends_with(suffix) {
        return Some(root.to_path_buf());
    }
    std::fs::read_dir(root)
        .ok()?
        .flatten()
        .filter(|entry| entry.path().is_dir())
        .find_map(|entry| find_folder(&entry.path(), suffix))
}

#[tokio::test]
async fn a_message_opens_as_plain_text_held_or_delivered() {
    let (t, app) = staged_app("mail-page-open").await;
    let html = b"From: Eve <eve@evil.test>\r\nSubject: Look\r\nContent-Type: text/html\r\n\r\n\
                 <p>Click <a href=\"https://evil.test\">here</a></p>\
                 <img src=\"https://evil.test/seen.gif\"><script>alert(1)</script>";
    let held = deliver(&t.db, &app, html, (passing(), Some("html"))).await;
    let detail = open(&t, app.id, &ids(&held).0).await.unwrap();
    let text = detail.text.expect("text");
    assert!(text.contains("Click here"), "{text}");
    for hidden in ["<", "seen.gif", "alert"] {
        assert!(!text.contains(hidden), "{hidden} in {text}");
    }

    let (id, run_id) = ids(&send(&t, &app, "pat@costco.com", "Invoice").await);
    let detail = open(&t, app.id, &id).await.unwrap();
    assert_eq!(detail.text.as_deref(), Some("Please find the invoice."));
    assert!(detail.kept && detail.function.is_some());
    assert_eq!(detail.attachments[0].name, "inv.pdf");
    assert_eq!(detail.runs[0].run_id, run_id);
    assert_eq!((detail.runs[0].attempt, detail.runs[0].attempts), (1, 3));

    let audited = "SELECT 1 FROM audit_events WHERE action = 'app.mail.opened'";
    let rows = t.db.query_all_raw(sea_orm::Statement::from_string(
        sea_orm::DatabaseBackend::Postgres,
        audited,
    ));
    assert_eq!(rows.await.unwrap().len(), 2);
    for unknown in ["m_01HZY00000000000000000000A", "m_1", "../x"] {
        let refused = open(&t, app.id, unknown).await.unwrap_err();
        assert_eq!(refused, (StatusCode::NOT_FOUND, "unknown_message"));
    }
}

#[tokio::test]
async fn a_file_is_given_out_only_when_it_was_scanned_and_is_no_program() {
    let (t, app) = staged_app("mail-page-files").await;
    let (held, _) = ids(&send(&t, &app, "stranger@evil.test", "Held").await);
    let (delivered, _) = ids(&send(&t, &app, "pat@costco.com", "Delivered").await);
    for id in [&held, &delivered] {
        assert_eq!(download(&t, app.id, id, 1).await.unwrap(), b"%PDF-1.4");
        for n in [0, 2] {
            let refused = download(&t, app.id, id, n).await.unwrap_err();
            assert_eq!(refused, (StatusCode::CONFLICT, "not_kept"));
        }
    }

    let blocked = Err((StatusCode::FORBIDDEN, "attachment_blocked"));
    let unscanned = Verdicts {
        virus: Verdict::Gray,
        ..passing()
    };
    let raw = message("stranger@evil.test", "Unscanned");
    let unscanned = deliver(&t.db, &app, &raw, (unscanned, Some("u"))).await;
    let id = ids(&unscanned).0;
    let detail = open(&t, app.id, &id).await.unwrap();
    assert_eq!(
        detail.attachments[0].blocked.as_deref(),
        Some("not_scanned")
    );
    assert_eq!(download(&t, app.id, &id, 1).await, blocked);

    let program = String::from_utf8(message("stranger@evil.test", "Program"))
        .unwrap()
        .replace("inv.pdf", "inv.exe");
    let program = deliver(&t.db, &app, program.as_bytes(), (passing(), Some("x"))).await;
    let id = ids(&program).0;
    let detail = open(&t, app.id, &id).await.unwrap();
    assert_eq!(
        detail.attachments[0].blocked.as_deref(),
        Some("blocked_type")
    );
    assert_eq!(download(&t, app.id, &id, 1).await, blocked);
}

#[tokio::test]
async fn only_a_failed_message_is_run_again_and_with_the_same_input() {
    let (t, app) = staged_app("mail-page-again").await;
    let (id, first) = one_of_each(&t, &app).await;
    let detail = open(&t, app.id, &id).await.unwrap();
    assert_eq!(detail.runs[0].error.as_deref(), Some("no such supplier"));

    let second = run_again(&t, app.id, &id).await.unwrap().expect("a run");
    assert_ne!(second, first);
    let detail = open(&t, app.id, &id).await.unwrap();
    assert_eq!(detail.message.state, MessageState::Running);
    let runs: Vec<&str> = detail.runs.iter().map(|r| r.run_id.as_str()).collect();
    assert_eq!(runs, [&second, &first], "newest first");
    let inputs = format!(
        "SELECT 1 FROM agentic_task_queue a JOIN agentic_task_queue b \
           ON a.spec->'payload'->'input' = b.spec->'payload'->'input' \
          WHERE a.task_id = '{first}' AND b.task_id = '{second}'"
    );
    assert_eq!(execute(&t.db, &inputs).await, 1, "the same input");

    // It is running, so not again; nor what never failed, nor what is not there.
    let not_failed = Err((StatusCode::CONFLICT, "not_failed"));
    assert_eq!(run_again(&t, app.id, &id).await, not_failed);
    for message in all(&t, app.id).await.messages {
        assert_eq!(run_again(&t, app.id, &message.id).await, not_failed);
    }
    let unknown = run_again(&t, app.id, "m_01HZY00000000000000000000A").await;
    assert_eq!(unknown, Err((StatusCode::NOT_FOUND, "unknown_message")));
}

#[tokio::test]
async fn a_released_and_a_discarded_message_change_state_in_the_list() {
    let (t, app) = staged_app("mail-page-moves").await;
    let (released, _) = ids(&send(&t, &app, "stranger@evil.test", "Good").await);
    let (discarded, _) = ids(&send(&t, &app, "stranger@evil.test", "Bad").await);
    let intake = crate::operate_state().mail_intake;
    let staging_of = (app.id, &AppEnvironment::Staging);
    intake
        .release(&t.db, staging_of, &released, t.guest_id)
        .await
        .unwrap();
    let path = Path((app.id, discarded.clone()));
    mail::discard_held((path, staging()), person(&t), None)
        .await
        .unwrap();

    let messages = all(&t, app.id).await.messages;
    let state = |id: &str| {
        let message = messages.iter().find(|m| m.id == id).unwrap();
        (message.state, message.reason.clone())
    };
    assert_eq!(messages.len(), 2, "each once");
    assert_eq!(state(&released), (MessageState::Running, None));
    assert_eq!(state(&discarded), (MessageState::Discarded, None));
    assert!(listed(&t, app.id, Filter::Held).await.is_empty());
    let gone = open(&t, app.id, &discarded).await.unwrap();
    assert!(!gone.kept && gone.text.is_none());
}

#[tokio::test]
async fn a_message_nobody_released_is_listed_as_expired_and_a_deleted_apps_list_goes() {
    let (t, app) = staged_app("mail-page-expired").await;
    // Older than held mail is kept, younger than the list is.
    let then = chrono::Utc::now() - held_mail::MAX_HELD_AGE - chrono::Duration::days(1);
    let raw = message("stranger@evil.test", "Too late");
    let request = oxy_custom_apps_runtime::mail_intake::MailRequest {
        target: oxy_custom_apps_runtime::mail_intake::MailTarget::Environment {
            app_id: app.id,
            environment: AppEnvironment::Staging,
        },
        raw: &raw,
        verdicts: passing(),
        source_id: Some("old"),
        received_at: then,
        test: false,
        released_by: None,
        hold_when_paused: true,
    };
    let intake = crate::operate_state().mail_intake;
    let id = ids(&intake.receive(&t.db, request).await.unwrap()).0;
    held_mail::sweep_expired(chrono::Utc::now(), None)
        .await
        .unwrap();
    let detail = open(&t, app.id, &id).await.unwrap();
    assert_eq!(detail.message.state, MessageState::Expired);
    assert_eq!(detail.message.reason.as_deref(), Some("sender_not_allowed"));
    assert!(!detail.kept);
    let missing = download(&t, app.id, &id, 1).await;
    assert_eq!(missing, Err((StatusCode::CONFLICT, "not_kept")));

    mail_deletions::delete_app_mail(app.id).await.unwrap();
    assert!(all(&t, app.id).await.messages.is_empty());
}
