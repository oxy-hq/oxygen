use uuid::Uuid;

use super::*;
use crate::lane::{LaneLimit, LaneMap, LaneRoom};

fn run(id: &str, group: Option<(&str, u32)>, available_for_secs: i64) -> StuckRun {
    StuckRun {
        run_id: id.to_string(),
        task_status: Some("running".to_string()),
        workspace_id: Uuid::from_u128(1),
        source_type: Some("app_function".to_string()),
        unclaimed_secs: 0,
        concurrency: group.map(|(key, max)| ConcurrencyGroup {
            key: key.to_string(),
            max,
        }),
        available_for_secs,
    }
}

fn ids(runs: &[StuckRun]) -> Vec<&str> {
    runs.iter().map(|r| r.run_id.as_str()).collect()
}

#[test]
fn a_null_column_is_no_group_and_a_max_below_one_is_one() {
    assert_eq!(ConcurrencyGroup::from_columns(None, Some(3)), None);
    assert_eq!(
        ConcurrencyGroup::from_columns(Some("a/p/m".into()), None),
        None
    );
    assert_eq!(
        ConcurrencyGroup::from_columns(Some(String::new()), Some(3)),
        None
    );
    for max in [0, -4] {
        let group = ConcurrencyGroup::from_columns(Some("a/p/m".into()), Some(max)).unwrap();
        assert_eq!(group.max, 1, "max {max}");
    }
    let group = ConcurrencyGroup::from_columns(Some("a/p/m".into()), Some(3)).unwrap();
    assert!(group.admits(2));
    assert!(!group.admits(3));
}

#[test]
fn runs_in_no_group_pass_untouched_and_in_order() {
    let mut room = GroupRoom::unreadable();
    let pending = vec![run("c", None, 0), run("a", None, -60), run("b", None, 5)];
    let (taken, left) = room.admit(pending);
    assert_eq!(ids(&taken), ["c", "a", "b"]);
    assert!(left.is_empty());
}

#[test]
fn a_full_group_holds_its_runs_and_others_are_not_counted_against_it() {
    let mut room = GroupRoom::new([("app/prod/model".to_string(), 2)]);
    let pending = vec![
        run("model-1", Some(("app/prod/model", 2)), 30),
        run("staging-1", Some(("app/staging/model", 2)), 30),
        run("other-1", Some(("app/prod/other", 1)), 30),
        run("plain", None, 30),
    ];
    let (taken, left) = room.admit(pending);
    assert_eq!(ids(&taken), ["staging-1", "other-1", "plain"]);
    assert_eq!(ids(&left), ["model-1"]);
}

#[test]
fn the_oldest_due_run_takes_the_place_and_one_not_yet_due_takes_none() {
    let mut room = GroupRoom::empty();
    let pending = vec![
        run("young", Some(("k", 1)), 5),
        run("delayed", Some(("k", 1)), -3_600),
        run("old", Some(("k", 1)), 90),
    ];
    let (taken, left) = room.admit(pending);
    assert_eq!(ids(&taken), ["old"]);
    assert_eq!(ids(&left), ["young", "delayed"]);

    // The place is spent: a second call on the same room takes nothing.
    let (taken, left) = room.admit(vec![run("later", Some(("k", 1)), 500)]);
    assert!(taken.is_empty());
    assert_eq!(ids(&left), ["later"]);
}

#[test]
fn a_delayed_run_alone_is_still_held() {
    let mut room = GroupRoom::empty();
    let (taken, left) = room.admit(vec![run("delayed", Some(("k", 3)), -1)]);
    assert!(taken.is_empty());
    assert_eq!(ids(&left), ["delayed"]);
}

#[test]
fn counts_that_could_not_be_read_hold_every_grouped_run() {
    let mut room = GroupRoom::unreadable();
    let pending = vec![run("grouped", Some(("k", 16)), 30), run("plain", None, 30)];
    let (taken, left) = room.admit(pending);
    assert_eq!(ids(&taken), ["plain"]);
    assert_eq!(ids(&left), ["grouped"]);
}

#[test]
fn keys_are_read_only_for_runs_in_a_group() {
    assert!(GroupRoom::keys_of(&[run("a", None, 0)]).is_empty());
    let keys = GroupRoom::keys_of(&[
        run("a", Some(("k2", 1)), 0),
        run("b", Some(("k1", 1)), 0),
        run("c", Some(("k2", 1)), 0),
    ]);
    assert_eq!(keys, ["k1", "k2"]);
}

/// The group filter runs before the lane's: in a lane that gives a workspace
/// one more place, a run its full group holds back does not take that place
/// from the workspace's other run, even though it is older.
#[test]
fn a_full_group_leaves_the_lanes_place_to_the_workspaces_other_run() {
    let lanes = LaneMap::new(&[("js", &["app_function"])]);
    let limit = LaneLimit {
        max_in_flight: None,
        max_in_flight_per_workspace: Some(2),
    };
    let ws = Uuid::from_u128(1);
    let mut room = LaneRoom::new([("js".to_string(), limit)], [("js".to_string(), ws, 1)])
        .with_groups(GroupRoom::new([("k".to_string(), 1)]));
    let mut held = run("held-by-group", Some(("k", 1)), 600);
    held.unclaimed_secs = 600;
    let mut free = run("free", None, 10);
    free.unclaimed_secs = 10;
    let (taken, left) = room.admit(vec![held, free], &lanes);
    assert_eq!(ids(&taken), ["free"]);
    assert_eq!(ids(&left), ["held-by-group"]);
}

/// With no lane limited, which is the normal case, a group still holds.
#[test]
fn a_group_holds_when_no_lane_is_limited() {
    let lanes = LaneMap::new(&[("js", &["app_function"])]);
    let mut room = LaneRoom::unlimited().with_groups(GroupRoom::new([("k".to_string(), 1)]));
    assert!(room.is_unlimited());
    let (taken, left) = room.admit(vec![run("a", Some(("k", 1)), 1), run("b", None, 1)], &lanes);
    assert_eq!(ids(&taken), ["b"]);
    assert_eq!(ids(&left), ["a"]);
}

#[test]
fn a_group_name_is_short_lower_case_and_has_no_slash() {
    for ok in [
        "model",
        "m",
        "3rd-party",
        "warehouse_writers",
        &"a".repeat(64),
    ] {
        assert!(is_group_name(ok), "{ok}");
    }
    for bad in [
        "",
        "Model",
        "-model",
        "_model",
        "a/b",
        "model ",
        "mödel",
        &"a".repeat(65),
    ] {
        assert!(!is_group_name(bad), "{bad}");
    }
}

#[test]
fn a_spec_outside_what_publish_accepts_is_no_group() {
    let spec = |group: &str, max| GroupSpec {
        group: group.to_string(),
        max,
    };
    assert_eq!(spec("model", 3).checked(), Some(spec("model", 3)));
    assert_eq!(spec("model", 1).checked(), Some(spec("model", 1)));
    assert_eq!(spec("model", 16).checked(), Some(spec("model", 16)));
    assert_eq!(spec("model", 0).checked(), None);
    assert_eq!(spec("model", 17).checked(), None);
    assert_eq!(spec("Model", 3).checked(), None);
}

#[test]
fn a_group_is_keyed_under_its_runs_app_scope() {
    let spec = GroupSpec {
        group: "model".to_string(),
        max: 3,
    };
    assert_eq!(
        ConcurrencyGroup::in_scope("app-1/production", &spec),
        ConcurrencyGroup {
            key: "app-1/production/model".to_string(),
            max: 3
        }
    );
    assert_eq!(
        ConcurrencyGroup::in_scope("app-1/dev-ana", &spec).key,
        "app-1/dev-ana/model"
    );
}
