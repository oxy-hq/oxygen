use std::collections::HashMap;

use uuid::Uuid;

use super::*;

fn lanes() -> LaneMap {
    LaneMap::new(&[
        ("heavy", &["airway", "airway_backfill_range"]),
        ("sandbox", &["isolation_agent"]),
    ])
}

fn workspace(n: u128) -> Uuid {
    Uuid::from_u128(n)
}

fn run(id: &str, kind: Option<&str>, workspace_id: Uuid, unclaimed_secs: u64) -> StuckRun {
    StuckRun {
        run_id: id.to_string(),
        task_status: Some("running".to_string()),
        workspace_id,
        source_type: kind.map(str::to_string),
        unclaimed_secs,
        concurrency: None,
        available_for_secs: 0,
    }
}

fn ids(runs: &[StuckRun]) -> Vec<&str> {
    runs.iter().map(|r| r.run_id.as_str()).collect()
}

fn limit(max: Option<u32>, per_workspace: Option<u32>) -> LaneLimit {
    LaneLimit {
        max_in_flight: max,
        max_in_flight_per_workspace: per_workspace,
    }
}

#[test]
fn a_kind_nobody_placed_and_a_run_with_no_kind_are_in_the_default_lane() {
    let lanes = lanes();
    assert_eq!(lanes.lane_of(Some("airway")), "heavy");
    assert_eq!(lanes.lane_of(Some("isolation_agent")), "sandbox");
    assert_eq!(lanes.lane_of(Some("a_kind_added_next_year")), DEFAULT_LANE);
    assert_eq!(lanes.lane_of(None), DEFAULT_LANE);
    assert_eq!(lanes.lanes(), vec!["default", "heavy", "sandbox"]);
    assert_eq!(
        lanes.kinds_of("heavy"),
        vec!["airway", "airway_backfill_range"]
    );
    assert!(lanes.kinds_of(DEFAULT_LANE).is_empty());
    assert!(lanes.has_lane("default") && lanes.has_lane("heavy") && !lanes.has_lane("gpu"));
}

#[test]
#[should_panic(expected = "kind `airway` is in two lanes")]
fn a_kind_in_two_lanes_is_refused() {
    LaneMap::new(&[("heavy", &["airway"]), ("slow", &["airway"])]);
}

#[test]
#[should_panic(expected = "by not being listed")]
fn kinds_cannot_be_listed_in_the_default_lane() {
    LaneMap::new(&[("default", &["workflow"])]);
}

#[test]
fn a_name_that_is_not_snake_case_is_not_a_lane_name() {
    for bad in [
        "",
        "Heavy",
        "heavy lane",
        "heavy'; --",
        "9lives",
        &"a".repeat(65),
    ] {
        assert!(!is_lane_name(bad), "{bad:?}");
    }
    for good in ["heavy", "compile_git", "js2"] {
        assert!(is_lane_name(good), "{good:?}");
    }
}

#[test]
fn with_no_limit_every_run_is_taken_in_the_order_given() {
    let pending = vec![
        run("young", Some("airway"), workspace(1), 1),
        run("old", Some("airway"), workspace(1), 90),
    ];
    let (taken, left) = LaneRoom::unlimited().admit(pending, &lanes());
    assert_eq!(ids(&taken), vec!["young", "old"]);
    assert!(left.is_empty());
}

#[test]
fn a_limit_that_is_not_set_makes_no_room_to_count() {
    let room = LaneRoom::new(
        [("heavy".to_string(), limit(None, None))],
        [("heavy".to_string(), workspace(1), 40)],
    );
    assert!(room.is_unlimited());
    assert_eq!(room.workspace_load(workspace(1)), 0);
}

#[test]
fn a_full_lane_takes_nothing_and_holds_no_other_lane() {
    let mut room = LaneRoom::new(
        [("sandbox".to_string(), limit(Some(2), None))],
        [("sandbox".to_string(), workspace(9), 2)],
    );
    let pending = vec![
        run("agent", Some("isolation_agent"), workspace(1), 30),
        run("pipeline", Some("airway"), workspace(1), 5),
        run("chat", None, workspace(1), 5),
    ];
    let (taken, left) = room.admit(pending, &lanes());
    assert_eq!(ids(&taken), vec!["pipeline", "chat"]);
    assert_eq!(ids(&left), vec!["agent"]);
}

#[test]
fn the_places_left_go_to_the_oldest_runs() {
    let mut room = LaneRoom::new(
        [("sandbox".to_string(), limit(Some(3), None))],
        [("sandbox".to_string(), workspace(9), 1)],
    );
    let pending = vec![
        run("b", Some("isolation_agent"), workspace(1), 20),
        run("c", Some("isolation_agent"), workspace(1), 10),
        run("a", Some("isolation_agent"), workspace(1), 30),
    ];
    let (taken, left) = room.admit(pending, &lanes());
    assert_eq!(ids(&taken), vec!["a", "b"]);
    assert_eq!(ids(&left), vec!["c"]);
}

#[test]
fn a_workspace_with_nothing_running_goes_before_one_with_a_backlog() {
    // Two places left. The busy workspace's runs are older, and still wait.
    let (busy, idle) = (workspace(1), workspace(2));
    let mut room = LaneRoom::new(
        [("heavy".to_string(), limit(Some(5), None))],
        [("heavy".to_string(), busy, 3)],
    );
    let pending = vec![
        run("busy-1", Some("airway"), busy, 500),
        run("busy-2", Some("airway"), busy, 400),
        run("idle-1", Some("airway"), idle, 20),
        run("idle-2", Some("airway"), idle, 10),
    ];
    let (taken, left) = room.admit(pending, &lanes());
    assert_eq!(ids(&taken), vec!["idle-1", "idle-2"]);
    assert_eq!(ids(&left), vec!["busy-1", "busy-2"]);
    assert_eq!(room.workspace_load(idle), 2);
}

#[test]
fn workspaces_level_with_each_other_take_turns() {
    let (one, two) = (workspace(1), workspace(2));
    let mut room = LaneRoom::new([("heavy".to_string(), limit(Some(3), None))], []);
    let pending = vec![
        run("one-a", Some("airway"), one, 90),
        run("one-b", Some("airway"), one, 80),
        run("one-c", Some("airway"), one, 70),
        run("two-a", Some("airway"), two, 10),
    ];
    let (taken, left) = room.admit(pending, &lanes());
    assert_eq!(ids(&taken), vec!["one-a", "two-a", "one-b"]);
    assert_eq!(ids(&left), vec!["one-c"]);
}

#[test]
fn one_workspace_cannot_pass_its_own_limit_while_the_lane_has_room() {
    let (one, two) = (workspace(1), workspace(2));
    let mut room = LaneRoom::new(
        [("sandbox".to_string(), limit(Some(10), Some(2)))],
        [("sandbox".to_string(), one, 1)],
    );
    let pending = vec![
        run("one-a", Some("isolation_agent"), one, 90),
        run("one-b", Some("isolation_agent"), one, 80),
        run("two-a", Some("isolation_agent"), two, 10),
    ];
    let (taken, left) = room.admit(pending, &lanes());
    assert_eq!(ids(&taken), vec!["two-a", "one-a"]);
    assert_eq!(ids(&left), vec!["one-b"]);
}

#[test]
fn a_limit_of_zero_closes_the_lane() {
    let mut room = LaneRoom::new([("heavy".to_string(), limit(Some(0), None))], []);
    let (taken, left) = room.admit(
        vec![run("pipeline", Some("airway"), workspace(1), 600)],
        &lanes(),
    );
    assert!(taken.is_empty());
    assert_eq!(ids(&left), vec!["pipeline"]);
}

#[test]
fn what_one_call_takes_the_next_call_counts() {
    let mut room = LaneRoom::new([("heavy".to_string(), limit(Some(1), None))], []);
    let lanes = lanes();
    let (first, _) = room.admit(vec![run("a", Some("airway"), workspace(1), 5)], &lanes);
    let (second, held) = room.admit(vec![run("b", Some("airway"), workspace(2), 5)], &lanes);
    assert_eq!(ids(&first), vec!["a"]);
    assert!(second.is_empty());
    assert_eq!(ids(&held), vec!["b"]);
}

#[test]
fn the_limit_admits_up_to_and_not_past_itself() {
    let both = limit(Some(3), Some(2));
    assert!(both.admits(2, 1));
    assert!(!both.admits(3, 1), "the lane is full");
    assert!(!both.admits(2, 2), "the workspace is at its share");
    assert!(limit(None, None).admits(u32::MAX, u32::MAX));
    assert!(!limit(Some(0), None).admits(0, 0));
}

/// A small generator: the cases are fixed by the seed, so a failure names one.
struct Cases(u64);

impl Cases {
    fn next(&mut self, below: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % below
    }
}

/// One generated backlog on the `heavy` lane: its limit, what each workspace
/// already runs, and what waits.
struct Backlog {
    max: Option<u32>,
    per_workspace: Option<u32>,
    running: HashMap<Uuid, u32>,
    pending: Vec<StuckRun>,
}

impl Backlog {
    /// `None` when the generated limit is no limit: nothing to check.
    fn generate(cases: &mut Cases) -> Option<Self> {
        let max = (cases.next(4) != 0).then(|| cases.next(6) as u32);
        let per_workspace = (cases.next(3) == 0).then(|| 1 + cases.next(3) as u32);
        let running = (1..=3)
            .map(|w| (workspace(w), cases.next(3) as u32))
            .collect();
        let pending = (0..cases.next(9))
            .map(|i| {
                let ws = workspace(1 + u128::from(cases.next(3)));
                // Distinct ages, so "oldest first" has one answer.
                run(&format!("r{i}"), Some("airway"), ws, 1_000 - i)
            })
            .collect();
        (max.is_some() || per_workspace.is_some()).then_some(Self {
            max,
            per_workspace,
            running,
            pending,
        })
    }

    fn room(&self) -> LaneRoom {
        let running = self
            .running
            .iter()
            .map(|(ws, n)| ("heavy".to_string(), *ws, *n));
        LaneRoom::new(
            [("heavy".to_string(), limit(self.max, self.per_workspace))],
            running,
        )
    }

    fn ran(&self, ws: Uuid) -> u32 {
        self.running.get(&ws).copied().unwrap_or(0)
    }
}

fn of(runs: &[StuckRun], ws: Uuid) -> impl Iterator<Item = &StuckRun> {
    runs.iter().filter(move |r| r.workspace_id == ws)
}

/// Nothing taken from a workspace is younger than something left of it.
fn assert_oldest_first(case: u32, ws: Uuid, taken: &[StuckRun], left: &[StuckRun]) {
    let youngest_taken = of(taken, ws).map(|r| r.unclaimed_secs).min();
    let oldest_left = of(left, ws).map(|r| r.unclaimed_secs).max();
    if let (Some(taken), Some(left)) = (youngest_taken, oldest_left) {
        assert!(taken > left, "case {case}: a younger run went first");
    }
}

/// Over a few thousand generated backlogs: no limit is passed, a run is left
/// only when its lane or its workspace is full, and a workspace's runs are
/// taken oldest first.
#[test]
fn admission_keeps_its_limits_wastes_no_place_and_keeps_each_workspaces_order() {
    let lanes = lanes();
    let mut cases = Cases(0x5eed);
    for case in 0..3_000 {
        let Some(backlog) = Backlog::generate(&mut cases) else {
            continue;
        };
        let (taken, left) = backlog.room().admit(backlog.pending.clone(), &lanes);
        assert_eq!(
            taken.len() + left.len(),
            backlog.pending.len(),
            "case {case}"
        );

        let before: u32 = backlog.running.values().sum();
        let in_lane = before + taken.len() as u32;
        let in_workspace = |ws: Uuid| backlog.ran(ws) + of(&taken, ws).count() as u32;
        // A lane or a workspace already over its limit stays where it was.
        let lane_cap = backlog.max.map_or(u32::MAX, |max| max.max(before));
        assert!(in_lane <= lane_cap, "case {case}: lane limit passed");
        for ws in (1..=3).map(workspace) {
            let cap = backlog
                .per_workspace
                .map_or(u32::MAX, |cap| cap.max(backlog.ran(ws)));
            assert!(
                in_workspace(ws) <= cap,
                "case {case}: workspace limit passed"
            );
            assert_oldest_first(case, ws, &taken, &left);
        }
        let limit = limit(backlog.max, backlog.per_workspace);
        for run in &left {
            assert!(
                !limit.admits(in_lane, in_workspace(run.workspace_id)),
                "case {case}: {} was left with room for it",
                run.run_id
            );
        }
    }
}
