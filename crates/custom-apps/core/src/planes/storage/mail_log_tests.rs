//! The mail log on the filesystem backend: order, paging, one state a message,
//! and what a key may be built from.

use super::super::held_mail::tests::id_at;
use super::super::tests::use_temp_state_dir;
use super::*;

const STAGING: AppEnvironment = AppEnvironment::Staging;

fn delivered(nth: usize, run: &str) -> LogState {
    LogState::Delivered {
        nth,
        run_id: run.into(),
    }
}

async fn say(app: Uuid, id: &str, state: LogState) {
    put(app, &STAGING, id, (&state, id.as_bytes().to_vec()))
        .await
        .unwrap();
}

fn ids(page: &LogPage) -> Vec<&str> {
    page.entries.iter().map(|e| e.id.as_str()).collect()
}

#[tokio::test]
async fn messages_are_listed_newest_first_and_paged_by_the_last_id() {
    let _state = use_temp_state_dir();
    let app = Uuid::new_v4();
    let made: Vec<String> = (1..=5).map(|n| id_at(1_000 * n, 7)).collect();
    for id in [2, 0, 4, 1, 3] {
        say(app, &made[id], LogState::Held).await;
    }
    let first = page(app, &STAGING, None, 2).await.unwrap();
    assert_eq!(ids(&first), [&made[4], &made[3]]);
    assert!(first.more);
    let second = page(app, &STAGING, Some(&made[3]), 2).await.unwrap();
    assert_eq!(ids(&second), [&made[2], &made[1]]);
    let last = page(app, &STAGING, Some(&made[1]), 2).await.unwrap();
    assert_eq!(ids(&last), [&made[0]]);
    assert!(!last.more);
    assert_eq!(first.entries[0].millis(), 5_000);
}

#[tokio::test]
async fn a_message_has_one_state_and_the_key_names_its_run() {
    let _state = use_temp_state_dir();
    let app = Uuid::new_v4();
    let id = id_at(1_000, 7);
    for state in [LogState::Held, delivered(1, "r-1"), delivered(2, "r-2")] {
        say(app, &id, state.clone()).await;
        let all = page(app, &STAGING, None, 10).await.unwrap().entries;
        assert_eq!(all.len(), 1, "{all:?}");
        assert_eq!(all[0].state, state);
        assert_eq!(all[0].read().await.unwrap(), Some(id.clone().into_bytes()));
        assert_eq!(
            find(app, &STAGING, &id).await.unwrap(),
            all.first().cloned()
        );
    }
    // Another environment's, and another app's, is not this one's.
    for (app, environment) in [(app, AppEnvironment::Production), (Uuid::new_v4(), STAGING)] {
        assert_eq!(find(app, &environment, &id).await.unwrap(), None);
    }
}

#[tokio::test]
async fn a_crash_between_the_write_and_the_delete_shows_the_later_state() {
    let _state = use_temp_state_dir();
    let app = Uuid::new_v4();
    let id = id_at(1_000, 7);
    say(app, &id, delivered(1, "r-1")).await;
    // What the delete would have taken.
    let left = format!("{}/held.json", message(app, &STAGING, &id).unwrap());
    put_key(&left, b"old".to_vec(), "application/json")
        .await
        .unwrap();
    let all = page(app, &STAGING, None, 10).await.unwrap().entries;
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].state, delivered(1, "r-1"));
}

#[tokio::test]
async fn of_two_runs_left_by_a_crash_the_later_one_shows_whatever_its_id() {
    let _state = use_temp_state_dir();
    let app = Uuid::new_v4();
    let id = id_at(1_000, 7);
    // Ids that sort both ways, and a tenth run, which as text sorts before a ninth.
    for (earlier, later) in [
        (delivered(1, "zzz"), delivered(2, "aaa")),
        (delivered(1, "aaa"), delivered(2, "zzz")),
        (delivered(9, "zzz"), delivered(10, "aaa")),
    ] {
        say(app, &id, later.clone()).await;
        // What the delete would have taken.
        let folder = message(app, &STAGING, &id).unwrap();
        let left = format!("{folder}/{}", earlier.file().unwrap());
        put_key(&left, b"old".to_vec(), "application/json")
            .await
            .unwrap();
        let all = page(app, &STAGING, None, 10).await.unwrap().entries;
        assert_eq!(all.len(), 1, "{all:?}");
        assert_eq!(all[0].state, later);
        let found = find(app, &STAGING, &id).await.unwrap().unwrap();
        assert_eq!(found.state, later);
        assert_eq!(found.read().await.unwrap(), Some(id.clone().into_bytes()));
    }
}

#[tokio::test]
async fn nothing_but_a_mail_id_and_a_run_id_makes_a_key() {
    let _state = use_temp_state_dir();
    let app = Uuid::new_v4();
    for id in [
        "",
        "m_",
        "m_1",
        "../../x",
        "m_../../../../etc/passwd/aaaaaa",
    ] {
        assert!(message(app, &STAGING, id).is_err(), "{id}");
        assert_eq!(find(app, &STAGING, id).await.unwrap(), None);
        assert!(page(app, &STAGING, Some(id), 5).await.is_err());
    }
    let id = id_at(1_000, 7);
    for run in ["", "a/b", "../r"] {
        let state = delivered(1, run);
        let refused = put(app, &STAGING, &id, (&state, Vec::new())).await;
        assert!(refused.is_err(), "{run}");
    }
}

#[tokio::test]
async fn the_log_is_swept_past_its_age_and_sits_outside_every_silo() {
    let _state = use_temp_state_dir();
    let app = Uuid::new_v4();
    let now = chrono::Utc::now();
    let id = |age: chrono::Duration| id_at((now - age).timestamp_millis(), 7);
    let (old, recent) = (
        id(MAX_LOG_AGE + chrono::Duration::hours(1)),
        id(MAX_LOG_AGE - chrono::Duration::hours(1)),
    );
    say(app, &old, LogState::Held).await;
    say(app, &recent, delivered(1, "r-1")).await;
    let pass = sweep_expired(now, None).await.unwrap();
    assert_eq!(pass.deleted, 1);
    let left = page(app, &STAGING, None, 10).await.unwrap();
    assert_eq!(ids(&left), [&recent]);

    let silo = oxy_shared::custom_apps_planes::storage::Silo::for_environment(app, &STAGING);
    let key = format!("{}x/held.json", prefix(app, &STAGING));
    assert!(oxy_shared::custom_apps_planes::storage::validate_in(&silo, &key).is_err());
}
