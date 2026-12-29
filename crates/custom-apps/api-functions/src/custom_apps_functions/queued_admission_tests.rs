use serde_json::json;

use super::*;

const ALL: [QueuedTrigger; 6] = [
    QueuedTrigger::Call,
    QueuedTrigger::Event,
    QueuedTrigger::Cron,
    QueuedTrigger::Manual,
    QueuedTrigger::ScheduleNow,
    QueuedTrigger::Webhook,
];

fn declared(check: bool, schedule: bool, webhook: bool) -> Declared {
    Declared {
        check,
        schedule,
        webhook,
        on: false,
        callable: false,
        task: false,
        mail: false,
        pipeline_source: false,
    }
}

fn state(schedules_enabled: bool, expired: bool) -> Option<EnvironmentState> {
    Some(EnvironmentState {
        schedules_enabled,
        expired,
        ..EnvironmentState::default()
    })
}

/// Production is unchanged: a cron fire, a webhook and Run now run whatever
/// the function declares. The one new refusal is `as=schedule` of a function
/// with no schedule, a trigger that did not exist before.
#[test]
fn production_admits_every_trigger_it_always_did() {
    let nothing = Declared::default();
    for trigger in [
        QueuedTrigger::Cron,
        QueuedTrigger::Manual,
        QueuedTrigger::Webhook,
    ] {
        assert_eq!(decide(trigger, nothing, true, None), Ok(()), "{trigger:?}");
    }
    assert_eq!(
        decide(QueuedTrigger::ScheduleNow, nothing, true, None),
        Err(QueuedRefusal::NotScheduled)
    );
    assert_eq!(
        decide(
            QueuedTrigger::ScheduleNow,
            declared(false, true, false),
            true,
            None
        ),
        Ok(())
    );
}

/// Outside production a manual run is a check and nothing else.
#[test]
fn a_manual_run_outside_production_is_a_check() {
    let on = state(true, false);
    assert_eq!(
        decide(
            QueuedTrigger::Manual,
            declared(true, false, false),
            false,
            None
        ),
        Ok(())
    );
    assert_eq!(
        decide(
            QueuedTrigger::Manual,
            declared(false, true, true),
            false,
            on
        ),
        Err(QueuedRefusal::NotACheck),
        "a scheduled function runs by hand only as its schedule (`as=schedule`)"
    );
}

/// Run now `as=schedule` needs a declared schedule and nothing else: the
/// switch is off and the run still goes, because a person asked for it.
#[test]
fn schedule_now_needs_a_schedule_and_ignores_the_switch() {
    let scheduled = declared(false, true, false);
    for environment_state in [None, state(false, false), state(false, true)] {
        assert_eq!(
            decide(
                QueuedTrigger::ScheduleNow,
                scheduled,
                false,
                environment_state
            ),
            Ok(())
        );
    }
    assert_eq!(
        decide(
            QueuedTrigger::ScheduleNow,
            declared(true, false, true),
            false,
            None
        ),
        Err(QueuedRefusal::NotScheduled),
        "a check is not a schedule"
    );
}

/// A cron fire outside production: a declared schedule, the switch on, and a
/// sandbox not past its expiry — in that order of refusal.
#[test]
fn a_cron_fire_outside_production_needs_the_switch_on_and_no_expiry() {
    let scheduled = declared(false, true, false);
    let fire = |s| decide(QueuedTrigger::Cron, scheduled, false, s);
    assert_eq!(fire(state(true, false)), Ok(()));
    assert_eq!(fire(state(false, false)), Err(QueuedRefusal::SchedulesOff));
    assert_eq!(fire(state(true, true)), Err(QueuedRefusal::Expired));
    assert_eq!(
        fire(None),
        Err(QueuedRefusal::SchedulesOff),
        "a state that was never read is off"
    );
    assert_eq!(
        decide(
            QueuedTrigger::Cron,
            declared(true, false, true),
            false,
            state(true, false)
        ),
        Err(QueuedRefusal::NotScheduled),
        "the build the runner resolved must still declare the schedule"
    );
}

/// A webhook outside production: the block in the resolved build, and a
/// sandbox not past its expiry. The schedules switch has nothing to say.
#[test]
fn a_webhook_outside_production_needs_its_block_and_no_expiry() {
    let hooked = declared(false, false, true);
    let deliver = |s| decide(QueuedTrigger::Webhook, hooked, false, s);
    assert_eq!(deliver(state(false, false)), Ok(()));
    assert_eq!(deliver(state(true, true)), Err(QueuedRefusal::Expired));
    assert_eq!(
        decide(
            QueuedTrigger::Webhook,
            declared(true, true, false),
            false,
            None
        ),
        Err(QueuedRefusal::NoWebhook)
    );
}

fn listening() -> Declared {
    Declared {
        on: true,
        ..Declared::default()
    }
}

fn events_state(events_enabled: bool, expired: bool) -> Option<EnvironmentState> {
    Some(EnvironmentState {
        events_enabled,
        expired,
        ..EnvironmentState::default()
    })
}

#[test]
fn event_is_admitted_in_production() {
    assert_eq!(
        decide(QueuedTrigger::Event, Declared::default(), true, None),
        Ok(())
    );
}

#[test]
fn event_is_refused_outside_production_when_the_switch_is_off() {
    let refusal = decide(
        QueuedTrigger::Event,
        listening(),
        false,
        events_state(false, false),
    );
    assert_eq!(refusal, Err(QueuedRefusal::EventsOff));
    let refused = QueuedRefused {
        environment: AppEnvironment::Staging,
        why: QueuedRefusal::EventsOff,
    };
    assert!(
        refused
            .message()
            .contains("events are off in this environment")
    );
}

#[test]
fn event_is_admitted_outside_production_when_the_switch_is_on_and_on_is_declared() {
    assert_eq!(
        decide(
            QueuedTrigger::Event,
            listening(),
            false,
            events_state(true, false)
        ),
        Ok(())
    );
}

#[test]
fn event_is_refused_when_the_function_declares_no_on() {
    assert_eq!(
        decide(
            QueuedTrigger::Event,
            Declared::default(),
            false,
            events_state(true, false)
        ),
        Err(QueuedRefusal::NoOn)
    );
}

#[test]
fn event_is_refused_in_a_sandbox_past_its_idle_expiry() {
    assert_eq!(
        decide(
            QueuedTrigger::Event,
            listening(),
            false,
            events_state(true, true)
        ),
        Err(QueuedRefusal::Expired)
    );
}

#[test]
fn on_is_read_from_the_manifest() {
    for (on, declares) in [
        (json!("a/b"), true),
        (json!(["a/b"]), true),
        (json!(""), false),
        (json!([]), false),
        (json!(5), false),
        (json!({ "table": "db:s.t" }), true),
        (json!([{ "table": "db:s.t" }]), true),
        (json!({}), false),
    ] {
        assert_eq!(
            Declared::of(Some(&json!({ "on": on.clone() }))).on,
            declares,
            "{on}"
        );
    }
}

/// A check outside production is admitted for a manual run only: being a
/// check opens no cron fire and no webhook.
#[test]
fn being_a_check_opens_no_other_trigger() {
    let check = declared(true, false, false);
    let off = state(false, false);
    assert_eq!(
        decide(QueuedTrigger::Cron, check, false, off),
        Err(QueuedRefusal::NotScheduled)
    );
    assert_eq!(
        decide(QueuedTrigger::Webhook, check, false, off),
        Err(QueuedRefusal::NoWebhook)
    );
}

#[test]
fn every_label_reads_as_its_trigger_and_an_unknown_one_fails_closed() {
    assert_eq!(
        QueuedTrigger::from_label(Some("manual")),
        QueuedTrigger::Manual
    );
    assert_eq!(
        QueuedTrigger::from_label(Some("schedule_now")),
        QueuedTrigger::ScheduleNow
    );
    assert_eq!(
        QueuedTrigger::from_label(Some("webhook")),
        QueuedTrigger::Webhook
    );
    for cron in [None, Some("scheduled")] {
        assert_eq!(
            QueuedTrigger::from_label(cron),
            QueuedTrigger::Cron,
            "{cron:?}"
        );
    }
    // A label this release does not know was queued by a newer one: it fails
    // closed instead of reading as a cron fire.
    for unknown in [Some("backfill"), Some("Manual"), Some("send")] {
        assert_eq!(
            QueuedTrigger::from_label(unknown),
            QueuedTrigger::Unknown,
            "{unknown:?}"
        );
    }
    assert_eq!(
        QueuedTrigger::from_label(Some("event")),
        QueuedTrigger::Event
    );
    assert_eq!(QueuedTrigger::from_label(Some("call")), QueuedTrigger::Call);
    assert_eq!(ALL.len(), 6);
}

#[test]
fn what_a_function_declares_is_read_from_its_manifest() {
    let full = json!({
        "check": true,
        "schedule": "0 * * * *",
        "webhook": { "secretVar": "SIGNING", "signatureHeader": "x-sig" },
    });
    assert_eq!(Declared::of(Some(&full)), declared(true, true, true));
    assert_eq!(Declared::of(None), Declared::default());
    // A schedule that is not a cron string, and a webhook block missing what
    // the route verifies with, declare nothing.
    let partial = json!({ "schedule": 5, "webhook": { "secretVar": "SIGNING" } });
    assert_eq!(Declared::of(Some(&partial)), Declared::default());
}

/// Each refusal says what to change, naming the environment.
#[test]
fn every_refusal_names_its_environment() {
    for why in [
        QueuedRefusal::NotACheck,
        QueuedRefusal::NotScheduled,
        QueuedRefusal::SchedulesOff,
        QueuedRefusal::NoWebhook,
        QueuedRefusal::Expired,
        QueuedRefusal::EventsOff,
        QueuedRefusal::NoOn,
        QueuedRefusal::NotATask,
        QueuedRefusal::NoMail,
    ] {
        let refused = QueuedRefused {
            environment: AppEnvironment::Dev {
                handle: "a1".into(),
            },
            why,
        };
        assert!(refused.message().contains("dev-a1"), "{why:?}");
    }
}

fn callable() -> Declared {
    Declared {
        callable: true,
        ..Declared::default()
    }
}

/// A call needs the callee to say `"callable": true`, in every environment,
/// production included; nothing else it declares matters.
#[test]
fn a_call_runs_only_a_callable_function_everywhere() {
    for production in [true, false] {
        assert_eq!(
            decide(QueuedTrigger::Call, Declared::default(), production, None),
            Err(QueuedRefusal::NotCallable),
            "production={production}"
        );
        assert_eq!(
            decide(QueuedTrigger::Call, callable(), production, None),
            Ok(()),
            "production={production}"
        );
    }
}

/// A sandbox idle past its expiry takes no call; staging has no expiry.
#[test]
fn a_call_is_refused_by_an_expired_sandbox() {
    assert_eq!(
        decide(QueuedTrigger::Call, callable(), false, state(false, true)),
        Err(QueuedRefusal::Expired)
    );
    assert_eq!(
        decide(QueuedTrigger::Call, callable(), false, state(false, false)),
        Ok(())
    );
}

/// A label nobody knows is never admitted, in any environment.
#[test]
fn an_unknown_trigger_is_never_admitted() {
    for production in [true, false] {
        assert_eq!(
            decide(QueuedTrigger::Unknown, callable(), production, None),
            Err(QueuedRefusal::UnknownTrigger)
        );
    }
}

fn taskable() -> Declared {
    Declared {
        task: true,
        ..Declared::default()
    }
}

/// A task needs the function to say `"task": true`, in every environment,
/// production included; being callable, scheduled or listening is not enough.
#[test]
fn a_task_runs_only_a_function_that_opts_in_everywhere() {
    let other = Declared {
        callable: true,
        schedule: true,
        on: true,
        ..Declared::default()
    };
    for production in [true, false] {
        assert_eq!(
            decide(QueuedTrigger::Task, other, production, None),
            Err(QueuedRefusal::NotATask),
            "production={production}"
        );
        assert_eq!(
            decide(QueuedTrigger::Task, taskable(), production, None),
            Ok(()),
            "production={production}"
        );
    }
}

/// A task outside production asks no switch, only a sandbox's expiry: the
/// schedules and events switches being off does not hold it.
#[test]
fn a_task_ignores_the_switches_and_is_refused_by_an_expired_sandbox() {
    assert_eq!(
        decide(QueuedTrigger::Task, taskable(), false, state(false, false)),
        Ok(())
    );
    assert_eq!(
        decide(QueuedTrigger::Task, taskable(), false, state(false, true)),
        Err(QueuedRefusal::Expired)
    );
}

/// `"task"` is read as a boolean; anything else declares nothing.
#[test]
fn task_is_read_from_the_manifest_as_a_boolean() {
    assert!(Declared::of(Some(&json!({ "task": true }))).task);
    assert!(!Declared::of(Some(&json!({ "task": "yes" }))).task);
    assert!(!Declared::of(Some(&json!({}))).task);
}

fn everything() -> Declared {
    Declared {
        check: true,
        schedule: true,
        webhook: true,
        on: true,
        callable: true,
        task: true,
        mail: true,
        pipeline_source: false,
    }
}

/// A pipeline page runs only a pipeline source, in every environment, and
/// not in an expired sandbox; whatever else the function declares does not
/// admit it.
#[test]
fn a_pipeline_page_runs_only_a_pipeline_source() {
    let source = Declared {
        pipeline_source: true,
        ..Declared::default()
    };
    for production in [true, false] {
        for declared in [Declared::default(), everything()] {
            for state in [None, state(true, false), state(false, true)] {
                assert_eq!(
                    decide(QueuedTrigger::Pipeline, declared, production, state),
                    Err(QueuedRefusal::NotAPipelineSource),
                    "production={production} declared={declared:?}"
                );
            }
        }
        assert_eq!(
            decide(
                QueuedTrigger::Pipeline,
                source,
                production,
                state(false, false)
            ),
            Ok(())
        );
    }
    let expired = Some(EnvironmentState {
        expired: true,
        ..EnvironmentState::default()
    });
    assert_eq!(
        decide(QueuedTrigger::Pipeline, source, false, expired),
        Err(QueuedRefusal::Expired)
    );
    assert_eq!(
        decide(QueuedTrigger::Pipeline, source, true, expired),
        Ok(())
    );
}

/// A pipeline source is started by nothing but its pipeline, production
/// included, even when its build (published before the publish check)
/// declares another trigger.
#[test]
fn a_pipeline_source_takes_no_other_run() {
    let source = Declared {
        pipeline_source: true,
        ..everything()
    };
    for production in [true, false] {
        for trigger in [
            QueuedTrigger::Manual,
            QueuedTrigger::ScheduleNow,
            QueuedTrigger::Cron,
            QueuedTrigger::Webhook,
            QueuedTrigger::Event,
            QueuedTrigger::Task,
            QueuedTrigger::Mail,
            QueuedTrigger::Call,
        ] {
            assert_eq!(
                decide(trigger, source, production, state(true, true)),
                Err(QueuedRefusal::PipelineOnly),
                "{trigger:?} production={production}"
            );
        }
        assert_eq!(
            decide(QueuedTrigger::Unknown, source, production, None),
            Err(QueuedRefusal::UnknownTrigger)
        );
    }
}

fn mailing() -> Declared {
    Declared {
        mail: true,
        ..Declared::default()
    }
}

/// A mail run needs the function's `mail` block everywhere, production
/// included: the address is the app's, and the build decides who answers it.
#[test]
fn a_mail_run_needs_the_mail_block_everywhere() {
    for production in [true, false] {
        assert_eq!(
            decide(QueuedTrigger::Mail, Declared::default(), production, None),
            Err(QueuedRefusal::NoMail),
            "production: {production}"
        );
        assert_eq!(
            decide(QueuedTrigger::Mail, mailing(), production, None),
            Ok(()),
            "production: {production}"
        );
    }
}

/// Being a check, a webhook or a task opens no mail run, and a switch is not
/// asked; only a sandbox's idle expiry refuses a function that declares it.
#[test]
fn a_mail_run_ignores_the_switches_and_is_refused_by_an_expired_sandbox() {
    let other = Declared {
        check: true,
        webhook: true,
        task: true,
        ..Declared::default()
    };
    assert_eq!(
        decide(QueuedTrigger::Mail, other, false, state(true, false)),
        Err(QueuedRefusal::NoMail)
    );
    assert_eq!(
        decide(QueuedTrigger::Mail, mailing(), false, state(false, false)),
        Ok(())
    );
    assert_eq!(
        decide(QueuedTrigger::Mail, mailing(), false, state(false, true)),
        Err(QueuedRefusal::Expired)
    );
    assert_eq!(
        decide(QueuedTrigger::Mail, mailing(), true, state(false, true)),
        Ok(()),
        "production has no idle expiry"
    );
}

#[test]
fn mail_is_read_from_the_manifest_as_a_block() {
    assert!(Declared::of(Some(&json!({ "mail": {} }))).mail);
    assert!(Declared::of(Some(&json!({ "mail": { "allowFrom": ["*@a.test"] } }))).mail);
    assert!(!Declared::of(Some(&json!({ "mail": null }))).mail);
    assert!(!Declared::of(Some(&json!({ "webhook": {} }))).mail);
    assert!(!Declared::of(None).mail);
}

#[test]
fn a_mail_refusal_names_the_block_and_its_environment() {
    let refused = QueuedRefused {
        environment: oxy_surface_core::custom_app_environment::AppEnvironment::Staging,
        why: QueuedRefusal::NoMail,
    };
    let message = refused.message();
    assert!(
        message.contains("`mail`") && message.contains("staging"),
        "{message}"
    );
}
