use chrono::{DateTime, Duration, TimeZone, Utc};
use serde_json::json;

use super::*;

fn now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 20, 3, 0, 0).unwrap()
}

fn pause(scope: PauseScope, until: Option<DateTime<Utc>>) -> Pause {
    Pause {
        scope,
        reason: "incident".into(),
        by: "ana@oxy.tech".into(),
        at: now() - Duration::hours(1),
        until,
    }
}

#[test]
fn a_pause_holds_until_its_instant_and_not_at_it() {
    let until = now() + Duration::minutes(5);
    let p = pause(PauseScope::All, Some(until));
    assert!(p.holds_at(until - Duration::nanoseconds(1)));
    assert!(!p.holds_at(until));
    assert!(!p.holds_at(until + Duration::seconds(1)));
    assert!(pause(PauseScope::All, None).holds_at(now() + Duration::days(9999)));
}

#[test]
fn a_schedule_scope_holds_only_a_cron_fire() {
    let pauses = FunctionPauses::default()
        .set_function("sync", pause(PauseScope::Schedule, None), now())
        .unwrap();
    assert!(
        pauses
            .function_pause("sync", PauseTrigger::ScheduledFire, now())
            .is_some()
    );
    assert!(
        pauses
            .function_pause("sync", PauseTrigger::Other, now())
            .is_none()
    );
    // The console still shows it.
    assert!(pauses.function_note("sync", now()).is_some());
}

#[test]
fn an_all_scope_holds_every_trigger_and_only_that_function() {
    let pauses = FunctionPauses::default()
        .set_function("sync", pause(PauseScope::All, None), now())
        .unwrap();
    for trigger in [PauseTrigger::ScheduledFire, PauseTrigger::Other] {
        assert!(pauses.function_pause("sync", trigger, now()).is_some());
        assert!(pauses.function_pause("other", trigger, now()).is_none());
    }
}

#[test]
fn only_a_cron_fire_is_a_scheduled_fire() {
    use QueuedTrigger as Q;
    assert_eq!(
        PauseTrigger::of_queued(Q::Cron),
        PauseTrigger::ScheduledFire
    );
    for other in [
        Q::Manual,
        Q::ScheduleNow,
        Q::Webhook,
        Q::Event,
        Q::Call,
        Q::Task,
        Q::Unknown,
    ] {
        assert_eq!(PauseTrigger::of_queued(other), PauseTrigger::Other);
    }
}

#[test]
fn an_expired_function_pause_does_not_hold_anywhere() {
    let until = now() - Duration::seconds(1);
    let stored = json!({ "sync": pause(PauseScope::All, Some(until)) });
    let pauses = FunctionPauses::from_json(&stored);
    assert!(
        pauses
            .function_pause("sync", PauseTrigger::Other, now())
            .is_none()
    );
    assert!(pauses.function_note("sync", now()).is_none());
    assert_eq!(pauses.live_function_count(now()), 0);
}

#[test]
fn the_app_is_paused_by_the_flag_unless_its_note_expired() {
    let empty = FunctionPauses::default();
    assert!(!empty.app_paused(false, now()));
    // A flag with no note: paused, with nothing to say why.
    assert!(empty.app_paused(true, now()));
    assert!(empty.app_note(now()).is_none());

    let live = empty.set_app_note(
        pause(PauseScope::All, Some(now() + Duration::hours(1))),
        now(),
    );
    assert!(live.app_paused(true, now()));
    assert!(live.app_note(now()).is_some());
    // A note does not pause an app whose flag is off.
    assert!(!live.app_paused(false, now()));

    let later = now() + Duration::hours(1);
    assert!(
        !live.app_paused(true, later),
        "an expired note opens the app"
    );
    assert!(live.app_note(later).is_none());
}

#[test]
fn the_app_note_is_always_scope_all() {
    let pauses = FunctionPauses::default().set_app_note(pause(PauseScope::Schedule, None), now());
    assert_eq!(pauses.app_note(now()).unwrap().scope, PauseScope::All);
}

#[test]
fn names_are_checked() {
    for good in ["a", "sync-menu", "a1", &"a".repeat(64)] {
        assert!(is_function_name(good), "{good}");
    }
    for bad in ["", "1a", "-a", "A", "a_b", "a b", "*", "é", &"a".repeat(65)] {
        assert!(!is_function_name(bad), "{bad}");
    }
    let err = FunctionPauses::default()
        .set_function("*", pause(PauseScope::All, None), now())
        .unwrap_err();
    assert_eq!(err.code(), "invalid_function_name");
}

#[test]
fn the_cap_counts_live_function_entries_and_not_the_app_note() {
    let mut pauses = FunctionPauses::default().set_app_note(pause(PauseScope::All, None), now());
    for i in 0..MAX_FUNCTION_PAUSES {
        pauses = pauses
            .set_function(&format!("f{i}"), pause(PauseScope::All, None), now())
            .unwrap();
    }
    assert_eq!(pauses.live_function_count(now()), MAX_FUNCTION_PAUSES);
    let err = pauses
        .set_function("one-more", pause(PauseScope::All, None), now())
        .unwrap_err();
    assert_eq!(err, PauseError::TooManyPauses);
    assert_eq!(err.code(), "too_many_pauses");
    // Replacing an existing entry is not growth.
    assert!(
        pauses
            .set_function("f0", pause(PauseScope::Schedule, None), now())
            .is_ok()
    );
}

#[test]
fn expired_entries_do_not_count_toward_the_cap_and_are_dropped_on_write() {
    let expired = now() - Duration::minutes(1);
    let mut object = serde_json::Map::new();
    for i in 0..MAX_FUNCTION_PAUSES {
        object.insert(
            format!("old{i}"),
            serde_json::to_value(pause(PauseScope::All, Some(expired))).unwrap(),
        );
    }
    object.insert(
        APP_KEY.into(),
        serde_json::to_value(pause(PauseScope::All, Some(expired))).unwrap(),
    );
    let pauses = FunctionPauses::from_json(&json!(object));
    let after = pauses
        .set_function("fresh", pause(PauseScope::All, None), now())
        .unwrap();
    assert_eq!(after.to_json().as_object().unwrap().len(), 1);
    assert!(after.to_json().get("fresh").is_some());
}

#[test]
fn clearing_removes_one_entry_and_drops_the_expired() {
    let expired = now() - Duration::minutes(1);
    let pauses = FunctionPauses::default()
        .set_function("a", pause(PauseScope::All, None), now())
        .unwrap()
        .set_function("b", pause(PauseScope::All, None), now())
        .unwrap()
        .set_function(
            "c",
            pause(PauseScope::All, Some(expired)),
            expired - Duration::hours(1),
        )
        .unwrap();
    let after = pauses.clear_function("a", now());
    assert!(after.function_note("a", now()).is_none());
    assert!(after.function_note("b", now()).is_some());
    assert!(
        after.to_json().get("c").is_none(),
        "the expired entry is dropped"
    );
    // Clearing the app note leaves the functions alone, and "*" is not a function.
    let with_note = after.set_app_note(pause(PauseScope::All, None), now());
    assert_eq!(with_note.clear_function(APP_KEY, now()), with_note);
    let cleared = with_note.clear_app_note(now());
    assert!(cleared.app_note(now()).is_none());
    assert!(cleared.function_note("b", now()).is_some());
}

#[test]
fn an_unreadable_value_is_no_pause() {
    for stored in [json!(null), json!([]), json!("x"), json!(7), json!({})] {
        let pauses = FunctionPauses::from_json(&stored);
        assert_eq!(pauses.live_function_count(now()), 0, "{stored}");
        assert!(pauses.app_note(now()).is_none());
    }
    // One bad entry does not take the good one with it.
    let stored = json!({
        "bad": { "scope": "everything" },
        "also-bad": 3,
        "good": pause(PauseScope::All, None),
    });
    let pauses = FunctionPauses::from_json(&stored);
    assert_eq!(pauses.live_function_count(now()), 1);
    assert!(pauses.function_note("good", now()).is_some());
}

#[test]
fn it_round_trips_the_wire_shape() {
    let stored = json!({
        "*": { "scope": "all", "reason": "r", "by": "a@b.c", "at": "2026-12-20T03:00:00Z", "until": null },
        "sync-menu": { "scope": "schedule", "reason": "r", "by": "a@b.c",
                       "at": "2026-12-20T03:00:00Z", "until": "2026-12-20T09:00:00Z" },
    });
    let pauses = FunctionPauses::from_json(&stored);
    assert_eq!(pauses.to_json(), stored);
    let missing_until =
        json!({ "f": { "scope": "all", "reason": "r", "by": "x", "at": "2026-12-20T03:00:00Z" } });
    assert_eq!(
        FunctionPauses::from_json(&missing_until).live_function_count(now()),
        1
    );
}

/// The two properties that matter, over a grid of starting maps, scopes and
/// instants in place of a generator: set-then-clear returns to the start
/// (less what had already expired), and an expired entry never holds.
#[test]
fn set_then_clear_returns_to_the_start_and_an_expired_entry_never_holds() {
    let offsets = [-3600, -1, 0, 1, 3600];
    let scopes = [PauseScope::All, PauseScope::Schedule];
    for start_until in offsets
        .map(|s| Some(now() + Duration::seconds(s)))
        .into_iter()
        .chain([None])
    {
        let start = FunctionPauses::default()
            .set_function(
                "base",
                pause(PauseScope::All, start_until),
                now() - Duration::days(1),
            )
            .unwrap();
        let live_start = FunctionPauses {
            entries: start.live(now()),
        };
        for scope in scopes {
            for until in offsets
                .map(|s| Some(now() + Duration::seconds(s)))
                .into_iter()
                .chain([None])
            {
                let set = start
                    .set_function("fresh", pause(scope, until), now())
                    .unwrap();
                assert_eq!(set.clear_function("fresh", now()), live_start);
                for trigger in [PauseTrigger::ScheduledFire, PauseTrigger::Other] {
                    let held = set.function_pause("fresh", trigger, now()).is_some();
                    let expired = until.is_some_and(|u| u <= now());
                    assert!(!(expired && held), "an expired pause held");
                }
                let noted = start.set_app_note(pause(scope, until), now());
                assert_eq!(noted.clear_app_note(now()), live_start);
                if until.is_some_and(|u| u <= now()) {
                    assert!(!noted.app_paused(true, now()));
                }
            }
        }
    }
}

/// The switch has lapsed only while it is stored on beside a note that ran
/// out: not while the note holds, not with no note (a pause from before notes
/// existed never ends by itself), and not once the switch is off.
#[test]
fn the_switch_has_lapsed_only_when_on_beside_a_note_that_ran_out() {
    let noted =
        |until| FunctionPauses::default().set_app_note(pause(PauseScope::All, until), now());
    let ran_out = noted(Some(now() + Duration::minutes(5)));
    let later = now() + Duration::minutes(6);
    assert!(ran_out.app_switch_lapsed(true, later));
    assert!(!ran_out.app_paused(true, later));
    assert!(
        !ran_out.app_switch_lapsed(true, now()),
        "the note still holds"
    );
    assert!(
        !ran_out.app_switch_lapsed(false, later),
        "the switch is off"
    );
    assert!(!noted(None).app_switch_lapsed(true, later), "no end");
    assert!(
        !FunctionPauses::default().app_switch_lapsed(true, later),
        "no note"
    );
    assert!(FunctionPauses::default().app_paused(true, later));
}

/// The hazard `app_switch_lapsed` exists for: a write drops the note that ran
/// out, and with the switch left on the app would read as paused again.
#[test]
fn a_write_after_the_note_ran_out_must_store_the_switch_off() {
    let until = now() + Duration::minutes(5);
    let later = until + Duration::hours(1);
    let stored = FunctionPauses::default().set_app_note(pause(PauseScope::All, Some(until)), now());
    assert!(stored.app_switch_lapsed(true, later));
    let written = stored
        .set_function("sync", pause(PauseScope::All, None), later)
        .unwrap();
    assert!(written.app_note(later).is_none());
    assert!(
        written.app_paused(true, later),
        "with the switch left on, the app is paused for ever"
    );
    assert!(!written.app_paused(false, later));
}
