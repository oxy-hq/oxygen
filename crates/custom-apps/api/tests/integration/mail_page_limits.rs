//! What the console's mail list must hold to under pressure: who is refused,
//! that one app never reads another's mail, that a long list is searched whole
//! and counted right, that a click made twice runs once, and that a list that
//! cannot be written never costs a delivery.

use axum::Json;
use axum::extract::{Extension, Path, Query};
use axum::http::StatusCode;
use chrono::{DateTime, Duration, Utc};
use oxy_authn::types::AppPublishTokenAuth;
use oxy_authz::AuthenticatedUser;
use oxy_custom_apps::storage::mail_log::{self, LogState};
use oxy_custom_apps::storage::{self, PutOptions, RetentionPolicy};
use oxy_custom_apps_runtime::mail_intake::{
    DropReason, MailOutcome, MailRequest, MailTarget, Verdict, Verdicts,
};
use oxy_custom_apps_runtime::mail_record::MailRecord;
use oxy_server::custom_apps_operate_door::mail::{
    self, AddSender, Filter, MailQuery, MessageState, Search,
};
use oxy_shared::custom_apps_planes::storage::Silo;
use oxy_surface_core::audit::RequestActor;
use oxy_surface_core::custom_app_environment::AppEnvironment;
use uuid::Uuid;

use crate::mail_in::{deliver, mailed_app, message, passing, queued_mail, set_paused};
use crate::mail_page::{
    Refused, all, download, execute, finish, ids, intake, listed, open, run_again, search, send,
};
use crate::mail_senders::{person, staged_app, staging};

const STAGING: AppEnvironment = AppEnvironment::Staging;

fn outsider() -> RequestActor {
    RequestActor::session(AuthenticatedUser {
        id: Uuid::new_v4(),
        email: Some("nobody@elsewhere.test".to_string()),
        name: "Nobody".to_string(),
        picture: None,
        credential: None,
        status: oxy_authz::UserStatus::Active,
    })
}

type Marker = Option<Extension<AppPublishTokenAuth>>;

type Answer = (&'static str, Option<Refused>);

/// Every route of the list, asked by `who`: what each refused with.
async fn asked_by(who: impl Fn() -> (RequestActor, Marker), app: Uuid, id: &str) -> Vec<Answer> {
    let mut answers = asked_of_the_app(&who, app).await;
    answers.extend(asked_of_a_message(&who, app, id).await);
    answers
}

async fn asked_of_the_app(who: &impl Fn() -> (RequestActor, Marker), app: Uuid) -> Vec<Answer> {
    let path = || (Path(app), staging());
    let (actor, marker) = who();
    let search = mail::search_messages(path(), actor, marker, Json(Search::default())).await;
    let (actor, marker) = who();
    let counts = mail::count_messages(path(), actor, marker).await;
    let (actor, marker) = who();
    let pattern = "ap@vendor.test".to_string();
    let check = mail::check_sender(path(), actor, marker, Json(AddSender { pattern })).await;
    vec![
        ("search", search.err().map(|e| (e.status, e.code))),
        ("counts", counts.err().map(|e| (e.status, e.code))),
        ("check", check.err().map(|e| (e.status, e.code))),
    ]
}

async fn asked_of_a_message(
    who: &impl Fn() -> (RequestActor, Marker),
    app: Uuid,
    id: &str,
) -> Vec<Answer> {
    let message = || (Path((app, id.to_string())), staging());
    let (actor, marker) = who();
    let open = mail::open_message(intake(), message(), actor, marker).await;
    let (actor, marker) = who();
    let file = (Path((app, id.to_string(), 1)), staging());
    let download = mail::download_attachment(intake(), file, actor, marker).await;
    let (actor, marker) = who();
    let run = mail::run_message(intake(), message(), actor, marker).await;
    vec![
        ("open", open.err().map(|e| (e.status, e.code))),
        ("download", download.err().map(|e| (e.status, e.code))),
        ("run", run.err().map(|e| (e.status, e.code))),
    ]
}

#[tokio::test]
async fn nobody_without_reach_and_no_publish_token_gets_an_answer_from_any_route() {
    let (t, app) = staged_app("mail-limits-who").await;
    let (id, run) = ids(&send(&t, &app, "pat@costco.com", "Private").await);
    finish(&t.db, &run, "failed").await;

    let refused = asked_by(|| (outsider(), None), app.id, &id).await;
    assert_eq!(refused.len(), 6);
    for (route, answer) in refused {
        let expected = (StatusCode::FORBIDDEN, "non_production_refused");
        assert_eq!(answer, Some(expected), "{route}");
    }
    // The token's own person has reach, and it still may not.
    let token = || {
        Some(Extension(AppPublishTokenAuth {
            token_id: Uuid::new_v4(),
            app_id: Some(app.id),
            machine_identity: None,
        }))
    };
    for (route, answer) in asked_by(|| (person(&t), token()), app.id, &id).await {
        let expected = (StatusCode::FORBIDDEN, "publish_token_refused");
        assert_eq!(answer, Some(expected), "{route}");
    }
    // None of it ran the function.
    assert_eq!(open(&t, app.id, &id).await.unwrap().runs.len(), 1);
}

#[tokio::test]
async fn a_message_is_only_its_own_apps_and_its_own_environments() {
    let (t, app) = staged_app("mail-limits-mine").await;
    let other = mailed_app(&t, "mail-limits-theirs").await;
    let (id, run) = ids(&send(&t, &app, "pat@costco.com", "Mine").await);
    finish(&t.db, &run, "failed").await;
    let (held, _) = ids(&send(&t, &app, "stranger@evil.test", "Held").await);

    let unknown = (StatusCode::NOT_FOUND, "unknown_message");
    for id in [&id, &held] {
        assert_eq!(open(&t, other.id, id).await.unwrap_err(), unknown);
        assert_eq!(run_again(&t, other.id, id).await, Err(unknown));
        let refused = download(&t, other.id, id, 1).await;
        assert_eq!(refused, Err((StatusCode::CONFLICT, "not_kept")));
        let production = Query(MailQuery { environment: None });
        let path = (Path((app.id, id.to_string())), production);
        let refused = mail::open_message(intake(), path, person(&t), None).await;
        assert_eq!(refused.unwrap_err().code, "unknown_message");
    }
}

/// `count` messages said straight to the log, one a second back from `newest`,
/// with the subject `subject(n)`; handled long ago, so each is delivered.
async fn logged(app: Uuid, (count, newest): (i64, DateTime<Utc>), subject: impl Fn(i64) -> String) {
    for n in 0..count {
        let at = newest - Duration::seconds(n);
        let id = id_at(at, n);
        let record = MailRecord {
            id: id.clone(),
            from: Some("pat@costco.com".into()),
            from_name: Some("Pat".into()),
            subject: subject(n),
            received_at: at,
            to: "app@mail.test".into(),
            verdicts: passing(),
            test: false,
            size: 10,
            attachment_count: 0,
            attachments: Vec::new(),
            reason: None,
            function: Some("receive".into()),
            run_ids: vec!["r1".into()],
            input: None,
        };
        let state = LogState::Delivered {
            nth: 1,
            run_id: "r1".into(),
        };
        let bytes = serde_json::to_vec(&record).unwrap();
        mail_log::put(app, &STAGING, &id, (&state, bytes))
            .await
            .unwrap();
    }
}

/// A mail id made at `at`.
fn id_at(at: DateTime<Utc>, tail: i64) -> String {
    const CROCKFORD: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
    let n = (u128::from(at.timestamp_millis().unsigned_abs()) << 80) | tail as u128;
    let digits = (0..26).rev().map(|i| (n >> (5 * i)) & 31);
    let body: String = digits.map(|d| char::from(CROCKFORD[d as usize])).collect();
    format!("m_{body}")
}

#[tokio::test]
async fn a_word_far_back_is_found_by_asking_again_and_each_answer_is_bounded() {
    let (t, app) = staged_app("mail-limits-long").await;
    let newest = Utc::now();
    logged(app.id, (1_203, newest), |n| match n {
        1_202 => "The needle".to_string(),
        _ => format!("Invoice {n}"),
    })
    .await;

    let mut answers = Vec::new();
    let mut cursor = None;
    loop {
        let body = Search {
            q: Some("needle".into()),
            cursor: cursor.take(),
            ..Search::default()
        };
        let found = search(&t, app.id, body).await;
        answers.push((found.messages.len(), found.searched_to));
        match found.next {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    let found: Vec<usize> = answers.iter().map(|(n, _)| *n).collect();
    assert_eq!(found, [0, 0, 1], "500 looked at, 500 more, then the rest");
    let reached: Vec<Option<i64>> = answers
        .iter()
        .map(|(_, at)| at.map(|at| (newest - at).num_seconds()))
        .collect();
    assert_eq!(reached, [Some(499), Some(999), None]);

    // Without words the same list is read whole, newest first, none twice.
    let mut seen = Vec::new();
    let mut cursor = None;
    loop {
        let body = Search {
            cursor: cursor.take(),
            limit: Some(100),
            ..Search::default()
        };
        let found = search(&t, app.id, body).await;
        seen.extend(found.messages.into_iter().map(|m| m.id));
        match found.next {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    assert_eq!(seen.len(), 1_203);
    assert!(seen.is_sorted_by(|a, b| a > b), "newest first, none twice");
}

#[tokio::test]
async fn counts_end_at_a_day_and_a_week_and_say_when_there_was_more() {
    let (t, app) = staged_app("mail-limits-counts").await;
    let now = Utc::now();
    let minute = Duration::minutes(1);
    let plain = |_: i64| "Invoice".to_string();
    // One page of the listing exactly, and then one either side of each edge.
    logged(app.id, (1_000, now), plain).await;
    for age in [Duration::days(1), Duration::days(7)] {
        logged(app.id, (1, now - age + minute), plain).await;
        logged(app.id, (1, now - age - minute), plain).await;
    }
    let counted = || async {
        let path = (Path(app.id), staging());
        mail::count_messages(path, person(&t), None)
            .await
            .unwrap()
            .0
    };
    let counts = counted().await;
    assert_eq!(counts.day.received, 1_001);
    assert_eq!(counts.week.received, 1_003, "the eighth day is not counted");
    assert!(!counts.capped);

    logged(app.id, (4_100, now - Duration::hours(2)), plain).await;
    let counts = counted().await;
    assert!(counts.capped, "{counts:?}");
    assert_eq!(counts.week.received, 5_000);
}

#[tokio::test]
async fn two_people_running_it_again_at_once_start_one_run() {
    let (t, app) = staged_app("mail-limits-race").await;
    let (id, run) = ids(&send(&t, &app, "pat@costco.com", "Broken").await);
    finish(&t.db, &run, "failed").await;
    let (one, two) = tokio::join!(run_again(&t, app.id, &id), run_again(&t, app.id, &id));
    let started: Vec<String> = [one, two]
        .into_iter()
        .filter_map(|answer| match answer {
            Ok(run) => run,
            // The second came after the first had started it.
            Err(refused) => {
                assert_eq!(refused, (StatusCode::CONFLICT, "not_failed"));
                None
            }
        })
        .collect();
    assert!(!started.is_empty());
    assert!(started.iter().all(|run| *run == started[0]), "{started:?}");
    let live = queued_mail(&t.db, app.id).await;
    assert_eq!(live.len(), 1, "one more run, not two: {live:?}");
    let runs = open(&t, app.id, &id).await.unwrap().runs;
    assert_eq!(runs.len(), 2, "the first and one more: {runs:?}");
}

#[tokio::test]
async fn a_paused_app_runs_nothing_again_and_the_message_stays_failed() {
    let (t, app) = staged_app("mail-limits-paused").await;
    let (id, run) = ids(&send(&t, &app, "pat@costco.com", "Broken").await);
    finish(&t.db, &run, "failed").await;
    set_paused(&t.db, app.id, true).await;
    assert_eq!(run_again(&t, app.id, &id).await, Ok(None));
    let detail = open(&t, app.id, &id).await.unwrap();
    assert_eq!(detail.message.state, MessageState::Failed);
    assert_eq!(detail.runs.len(), 1);

    set_paused(&t.db, app.id, false).await;
    assert!(run_again(&t, app.id, &id).await.unwrap().is_some());
}

#[tokio::test]
async fn a_list_that_cannot_be_written_costs_no_delivery_and_no_hold() {
    let (t, app) = staged_app("mail-limits-broken").await;
    // The first message makes the log's root; a file in its place breaks it.
    send(&t, &app, "pat@costco.com", "First").await;
    let state = std::path::PathBuf::from(std::env::var("OXY_STATE_DIR").unwrap());
    let root = crate::mail_page::find_folder(&state, mail_log::LOG_ROOT.trim_end_matches('/'))
        .expect("the log's root");
    std::fs::remove_dir_all(&root).unwrap();
    std::fs::write(&root, b"in the way").unwrap();

    let delivered = send(&t, &app, "pat@costco.com", "Second").await;
    assert!(
        matches!(delivered, MailOutcome::Delivered { .. }),
        "{delivered:?}"
    );
    let held = send(&t, &app, "stranger@evil.test", "Third").await;
    assert!(matches!(held, MailOutcome::Held { .. }), "{held:?}");
    let queued = queued_mail(&t.db, app.id).await;
    assert_eq!(queued.len(), 2);
}

#[tokio::test]
async fn a_flood_of_refused_mail_lists_a_hundred_an_hour_and_refuses_the_rest() {
    let (t, app) = staged_app("mail-limits-flood").await;
    let virus = Verdicts {
        virus: Verdict::Fail,
        ..passing()
    };
    let raw = message("pat@costco.com", "Virus");
    for n in 0..103 {
        let source = format!("v{n}");
        let outcome = deliver(&t.db, &app, &raw, (virus, Some(&source))).await;
        let dropped = MailOutcome::Dropped {
            id: ids(&outcome).0,
            reason: DropReason::Virus,
        };
        assert_eq!(outcome, dropped);
    }
    let mut listed = 0;
    let mut cursor = None;
    loop {
        let body = Search {
            state: Some(Filter::Rejected),
            cursor: cursor.take(),
            limit: Some(100),
            ..Search::default()
        };
        let found = search(&t, app.id, body).await;
        listed += found.messages.len();
        match found.next {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    assert_eq!(listed, 100);
    // It costs nobody else their line.
    send(&t, &app, "pat@costco.com", "Fine").await;
    let delivered = self::listed(&t, app.id, Filter::Delivered).await;
    assert_eq!(delivered.len(), 1);
}

#[tokio::test]
async fn what_the_app_did_to_its_files_since_is_what_a_person_gets_and_no_program() {
    let (t, app) = staged_app("mail-limits-files").await;
    let (id, _) = ids(&send(&t, &app, "pat@costco.com", "Invoice").await);
    let silo = Silo::for_environment(app.id, &STAGING);
    let path = format!("mail/{id}/1-inv.pdf");
    let options = PutOptions {
        allow_overwrite: true,
        ..PutOptions::default()
    };
    let none = RetentionPolicy::default();
    // A Windows program: `MZ`, and at 0x3c where its `PE` header is.
    let mut program = vec![0u8; 0x44];
    program[..2].copy_from_slice(b"MZ");
    program[0x3c] = 0x40;
    program[0x40..].copy_from_slice(b"PE\0\0");
    storage::put(&silo, &path, program, options, &none)
        .await
        .unwrap();
    let refused = download(&t, app.id, &id, 1).await;
    assert_eq!(refused, Err((StatusCode::FORBIDDEN, "attachment_blocked")));

    for file in ["1-inv.pdf", "body.txt"] {
        let key = silo.key(&format!("mail/{id}/{file}"));
        storage::delete(&silo, &[key]).await.unwrap();
    }
    let gone = download(&t, app.id, &id, 1).await;
    assert_eq!(gone, Err((StatusCode::CONFLICT, "not_kept")));
    let detail = open(&t, app.id, &id).await.unwrap();
    assert!(!detail.kept && detail.text.is_none());
    assert_eq!(detail.message.subject, "Invoice", "its line is still there");
}

#[tokio::test]
async fn a_name_in_another_script_is_found_and_strange_words_break_nothing() {
    let (t, app) = staged_app("mail-limits-words").await;
    let subject = "=?utf-8?B?SMOTQSDEkMagTiDQodCn0IHQog==?=";
    let raw = String::from_utf8(message("pat@costco.com", "SUBJECT"))
        .unwrap()
        .replace("SUBJECT", subject);
    deliver(&t.db, &app, raw.as_bytes(), (passing(), Some("u"))).await;
    let long = "x".repeat(5_000);
    let cases = [
        ("hóa đơn", 1),
        ("счёт", 1),
        ("HÓA ĐƠN СЧЁТ", 1),
        ("%", 0),
        (".*", 0),
        ("\u{0}", 0),
        (long.as_str(), 0),
        ("   ", 1),
    ];
    for (words, expected) in cases {
        let body = Search {
            q: Some(words.to_string()),
            ..Search::default()
        };
        let found = search(&t, app.id, body).await.messages.len();
        assert_eq!(found, expected, "{words:.20}");
    }
}

#[tokio::test]
async fn opening_and_taking_are_audited_without_a_word_of_the_message() {
    let (t, app) = staged_app("mail-limits-audit").await;
    let (id, run) = ids(&send(&t, &app, "pat@costco.com", "Secret subject").await);
    finish(&t.db, &run, "failed").await;
    open(&t, app.id, &id).await.unwrap();
    download(&t, app.id, &id, 1).await.unwrap();
    run_again(&t, app.id, &id).await.unwrap();
    for action in [
        "app.mail.opened",
        "app.mail.attachment_taken",
        "app.mail.run_again",
    ] {
        let named = format!(
            "SELECT 1 FROM audit_events e WHERE action = '{action}' \
                AND to_jsonb(e)::text LIKE '%{id}%'"
        );
        assert_eq!(execute(&t.db, &named).await, 1, "{action}");
    }
    let told = "SELECT 1 FROM audit_events e WHERE action LIKE 'app.mail.%' AND \
                (to_jsonb(e)::text ILIKE '%secret subject%' OR \
                 to_jsonb(e)::text ILIKE '%pat@costco.com%' OR \
                 to_jsonb(e)::text ILIKE '%inv.pdf%')";
    assert_eq!(execute(&t.db, told).await, 0);
}

#[tokio::test]
async fn one_environments_mail_is_never_listed_in_another() {
    let (t, app) = staged_app("mail-limits-nofn").await;
    let raw = message("pat@costco.com", "To production");
    let request = MailRequest {
        target: MailTarget::Environment {
            app_id: app.id,
            environment: AppEnvironment::Production,
        },
        raw: &raw,
        verdicts: passing(),
        source_id: Some("p"),
        received_at: Utc::now(),
        test: false,
        released_by: None,
        hold_when_paused: true,
    };
    let intake = crate::operate_state().mail_intake;
    let outcome = intake.receive(&t.db, request).await.unwrap();
    assert!(outcome.run_id().is_some(), "{outcome:?}");
    assert!(all(&t, app.id).await.messages.is_empty(), "not staging's");
    let production = Query(MailQuery { environment: None });
    let body = Json(Search::default());
    let found = mail::search_messages((Path(app.id), production), person(&t), None, body).await;
    let subjects: Vec<String> = found
        .unwrap()
        .0
        .messages
        .into_iter()
        .map(|m| m.subject)
        .collect();
    assert_eq!(subjects, ["To production"]);
}
