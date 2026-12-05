//! Every kind of finding, and the order they come in.

use super::super::stats::Source;
use super::findings::{
    ErrorWindow, Facts, Finding, LockFact, PodFact, SourceFact, Stall, TenantFact, duration,
    findings,
};

fn kinds(f: &[Finding]) -> Vec<(&'static str, &'static str)> {
    f.iter().map(|f| (f.severity, f.kind)).collect()
}

fn tenant(id: &str) -> TenantFact {
    TenantFact {
        id: id.into(),
        label: id.into(),
        unreadable: None,
        stall: None,
        tier: Some("healthy".into()),
        reasons: vec![],
    }
}

fn pod(name: &str) -> PodFact {
    PodFact {
        name: name.into(),
        unreachable: None,
        breaker_state: Some("closed".into()),
        connections_active: 1,
        connections_max: Some(50),
        queued_recent: vec![],
    }
}

fn lock(held_ms: u64, waiting: u64, in_transaction: bool, idle: bool) -> LockFact {
    LockFact {
        tenant: "pokehouse".into(),
        label: "pokehouse".into(),
        held_ms,
        user: Some("svc_app".into()),
        in_transaction,
        idle,
        waiting,
    }
}

fn one(facts: Facts) -> Finding {
    let mut f = findings(&facts);
    assert_eq!(f.len(), 1, "{f:?}");
    f.remove(0)
}

#[test]
fn a_healthy_state_has_no_findings() {
    let facts = Facts {
        sources: vec![SourceFact {
            name: "fleet",
            source: Source::ok(),
        }],
        tenants: vec![tenant("a")],
        pods: vec![pod("dp-0")],
        ..Facts::default()
    };
    assert!(findings(&facts).is_empty());
}

/// A read that failed must show up. An empty list would read as "all clear".
#[test]
fn a_source_that_could_not_be_read_is_a_finding_not_an_absence() {
    let down = |name| SourceFact {
        name,
        source: Source::unavailable("pool timed out"),
    };
    let facts = Facts {
        sources: vec![
            down("pods"),
            down("runs"),
            down("health"),
            SourceFact {
                name: "history",
                source: Source::not_configured("off"),
            },
            SourceFact {
                name: "events",
                source: Source::unsupported("old"),
            },
        ],
        ..Facts::default()
    };
    let f = findings(&facts);
    assert_eq!(
        f.len(),
        3,
        "not configured and unsupported are not failures"
    );
    assert!(
        f.iter()
            .all(|f| f.kind == "source_unavailable" && f.severity == "warn")
    );
    let pods = f.iter().find(|f| f.target.page == "pods").unwrap();
    assert_eq!(pods.title, "Could not read the data-plane pods");
    assert_eq!(pods.detail.as_deref(), Some("pool timed out"));
    assert!(f.iter().any(|f| f.title == "Could not read maintenance runs" && f.target.page == "maintenance"));
}

#[test]
fn an_unreadable_tenant_is_danger() {
    let mut t = tenant("orphan");
    t.unreadable = Some("scan timed out".into());
    let f = one(Facts {
        tenants: vec![t],
        ..Facts::default()
    });
    assert_eq!((f.kind, f.severity), ("tenant_unreadable", "danger"));
    assert_eq!(f.target.tenant_id.as_deref(), Some("orphan"));
    assert_eq!(f.detail.as_deref(), Some("scan timed out"));
}

#[test]
fn a_stalled_tenant_says_how_long_and_how_much_waits() {
    let mut t = tenant("pokehouse");
    t.stall = Some(Stall {
        last_run_stalled: false,
        runs_without_merge: 3,
        backlog_files: Some(14000),
    });
    let f = one(Facts {
        tenants: vec![t.clone()],
        ..Facts::default()
    });
    assert_eq!((f.kind, f.severity), ("compaction_stalled", "danger"));
    assert_eq!(
        f.detail.as_deref(),
        Some("merged nothing in its last 3 runs, 14000 files waiting")
    );
    t.stall = Some(Stall {
        last_run_stalled: true,
        runs_without_merge: 1,
        backlog_files: None,
    });
    let f = one(Facts {
        tenants: vec![t],
        ..Facts::default()
    });
    assert_eq!(f.detail.as_deref(), Some("last run stopped as stalled"));
    assert_eq!(f.target.page, "maintenance");
}

#[test]
fn many_tenants_at_critical_tier_are_one_finding_that_points_at_the_list() {
    let critical = |id: &str| {
        let mut t = tenant(id);
        t.tier = Some("critical".into());
        t
    };
    let few = findings(&Facts {
        tenants: vec![critical("a"), critical("b"), critical("c")],
        ..Facts::default()
    });
    assert_eq!(few.len(), 3, "up to the limit, one each");
    assert_eq!(few[0].target.tenant_id.as_deref(), Some("a"));

    let many = findings(&Facts {
        tenants: vec![
            critical("a"),
            critical("b"),
            critical("c"),
            critical("d"),
            critical("e"),
        ],
        ..Facts::default()
    });
    assert_eq!(many.len(), 1);
    assert_eq!(many[0].title, "5 tenants are at critical tier");
    assert_eq!(many[0].detail.as_deref(), Some("a, b, c and 2 more"));
    assert_eq!(
        (many[0].target.page, many[0].target.tenant_id.clone()),
        ("tenant", None)
    );
}

#[test]
fn a_critical_tenant_is_a_warning_unless_it_is_already_stalled_or_unreadable() {
    let mut critical = tenant("a");
    critical.tier = Some("critical".into());
    critical.reasons = vec!["snapshot depth 9000".into()];
    let f = one(Facts {
        tenants: vec![critical.clone()],
        ..Facts::default()
    });
    assert_eq!((f.kind, f.severity), ("tier_critical", "warn"));
    assert_eq!(f.detail.as_deref(), Some("snapshot depth 9000"));

    let mut stalled = critical.clone();
    stalled.stall = Some(Stall {
        last_run_stalled: true,
        runs_without_merge: 0,
        backlog_files: None,
    });
    assert_eq!(
        kinds(&findings(&Facts {
            tenants: vec![stalled],
            ..Facts::default()
        })),
        [("danger", "compaction_stalled")]
    );
    let mut unreadable = critical;
    unreadable.unreadable = Some("x".into());
    assert_eq!(
        kinds(&findings(&Facts {
            tenants: vec![unreadable],
            ..Facts::default()
        })),
        [("danger", "tenant_unreadable")]
    );
}

#[test]
fn a_write_lock_held_over_a_minute_is_danger_with_a_waiter_and_warn_without() {
    let f = one(Facts {
        locks: vec![lock(250_000, 2, true, true)],
        ..Facts::default()
    });
    assert_eq!((f.kind, f.severity), ("write_lock_held", "danger"));
    assert_eq!(f.title, "pokehouse write lock held 4m 10s");
    assert_eq!(
        f.detail.as_deref(),
        Some("idle transaction by svc_app, 2 writers waiting")
    );
    assert_eq!(f.target.page, "activity");

    let f = one(Facts {
        locks: vec![lock(61_000, 0, false, false)],
        ..Facts::default()
    });
    assert_eq!(f.severity, "warn");
    assert_eq!(f.detail.as_deref(), Some("held by svc_app"));
    let f = one(Facts {
        locks: vec![lock(90_000, 1, true, false)],
        ..Facts::default()
    });
    assert_eq!(
        f.detail.as_deref(),
        Some("transaction by svc_app, 1 writer waiting")
    );
}

#[test]
fn a_lock_held_for_a_minute_or_less_is_not_a_finding() {
    assert!(
        findings(&Facts {
            locks: vec![lock(60_000, 5, true, true)],
            ..Facts::default()
        })
        .is_empty()
    );
}

#[test]
fn a_pod_that_did_not_answer_is_danger() {
    let mut p = pod("10.0.0.2:8080");
    p.unreachable = Some("no answer from Airhouse: timed out".into());
    let f = one(Facts {
        pods: vec![p],
        ..Facts::default()
    });
    assert_eq!(
        (f.kind, f.severity, f.target.page),
        ("pod_unreachable", "danger", "pods")
    );
}

#[test]
fn a_breaker_that_is_not_closed_is_danger() {
    for state in ["open", "half_open"] {
        let mut p = pod("dp-0");
        p.breaker_state = Some(state.into());
        assert_eq!(
            kinds(&findings(&Facts {
                pods: vec![p],
                ..Facts::default()
            })),
            [("danger", "breaker_open")]
        );
    }
    let mut p = pod("dp-0");
    p.breaker_state = Some("Closed".into());
    assert!(
        findings(&Facts {
            pods: vec![p],
            ..Facts::default()
        })
        .is_empty()
    );
}

#[test]
fn connections_at_ninety_percent_of_the_limit_warn() {
    let mut p = pod("dp-0");
    (p.connections_active, p.connections_max) = (45, Some(50));
    assert_eq!(
        kinds(&findings(&Facts {
            pods: vec![p.clone()],
            ..Facts::default()
        })),
        [("warn", "connections_near_limit")]
    );
    p.connections_active = 44;
    assert!(
        findings(&Facts {
            pods: vec![p.clone()],
            ..Facts::default()
        })
        .is_empty()
    );
    (p.connections_active, p.connections_max) = (500, None);
    assert!(
        findings(&Facts {
            pods: vec![p],
            ..Facts::default()
        })
        .is_empty(),
        "no limit, no nearness"
    );
}

#[test]
fn a_queue_in_three_of_the_last_five_minutes_warns() {
    let mut p = pod("dp-0");
    p.queued_recent = vec![0, 1, 0, 2, 1];
    assert_eq!(
        kinds(&findings(&Facts {
            pods: vec![p.clone()],
            ..Facts::default()
        })),
        [("warn", "queries_queued")]
    );
    p.queued_recent = vec![0, 1, 0, 2, 0];
    assert!(
        findings(&Facts {
            pods: vec![p.clone()],
            ..Facts::default()
        })
        .is_empty()
    );
    // Older minutes than the last five do not count.
    p.queued_recent = vec![3, 3, 3, 3, 0, 0, 0, 0, 0];
    assert!(
        findings(&Facts {
            pods: vec![p],
            ..Facts::default()
        })
        .is_empty()
    );
}

#[test]
fn the_error_rate_warns_at_two_percent_and_is_danger_at_ten() {
    let rate = |queries, bad| {
        findings(&Facts {
            window: Some(ErrorWindow {
                queries,
                bad,
                minutes: 5,
            }),
            ..Facts::default()
        })
    };
    assert!(rate(1000, 19).is_empty());
    assert_eq!(kinds(&rate(1000, 20)), [("warn", "error_rate_high")]);
    assert_eq!(kinds(&rate(1000, 99)), [("warn", "error_rate_high")]);
    assert_eq!(kinds(&rate(1000, 100)), [("danger", "error_rate_high")]);
    let f = &rate(200, 30)[0];
    assert_eq!(f.title, "15.0% of queries are failing");
    assert_eq!(
        f.detail.as_deref(),
        Some("30 of 200 queries failed or timed out in the last 5 minutes")
    );
}

#[test]
fn a_small_window_says_nothing_about_a_rate() {
    let rate = |queries, bad| {
        findings(&Facts {
            window: Some(ErrorWindow {
                queries,
                bad,
                minutes: 5,
            }),
            ..Facts::default()
        })
    };
    assert!(rate(19, 19).is_empty());
    assert_eq!(rate(20, 20).len(), 1);
}

/// Danger first, then kinds in their fixed order, then by tenant.
#[test]
fn findings_come_danger_first_in_a_stable_order() {
    let mut unreadable = tenant("zeta");
    unreadable.unreadable = Some("x".into());
    let mut stalled_b = tenant("beta");
    stalled_b.stall = Some(Stall {
        last_run_stalled: true,
        runs_without_merge: 0,
        backlog_files: None,
    });
    let mut stalled_a = tenant("alpha");
    stalled_a.stall = stalled_b.stall.clone();
    let mut critical = tenant("gamma");
    critical.tier = Some("critical".into());
    let mut hot = pod("dp-0");
    hot.connections_active = 50;
    let mut dead = pod("dp-1");
    dead.unreachable = Some("down".into());
    let facts = Facts {
        sources: vec![SourceFact {
            name: "events",
            source: Source::unavailable("x"),
        }],
        tenants: vec![critical, stalled_b, unreadable, stalled_a],
        pods: vec![hot, dead],
        locks: vec![lock(70_000, 1, true, true)],
        window: Some(ErrorWindow {
            queries: 100,
            bad: 3,
            minutes: 5,
        }),
    };
    let f = findings(&facts);
    assert_eq!(
        kinds(&f),
        [
            ("danger", "tenant_unreadable"),
            ("danger", "compaction_stalled"),
            ("danger", "compaction_stalled"),
            ("danger", "write_lock_held"),
            ("danger", "pod_unreachable"),
            ("warn", "error_rate_high"),
            ("warn", "connections_near_limit"),
            ("warn", "tier_critical"),
            ("warn", "source_unavailable"),
        ]
    );
    assert_eq!(f[1].target.tenant_id.as_deref(), Some("alpha"));
    assert_eq!(f[2].target.tenant_id.as_deref(), Some("beta"));
    // The same facts give the same list.
    assert_eq!(findings(&facts), f);
}

#[test]
fn durations_read_as_a_person_would_say_them() {
    assert_eq!(duration(45_000), "45s");
    assert_eq!(duration(250_000), "4m 10s");
    assert_eq!(duration(3_720_000), "1h 2m");
}
