//! Is a tenant's compaction still merging files?
//!
//! The question the maintenance history exists to answer and that nothing asked
//! for four days: from 2026-11-30 every drain run on `pokehouse` planned for
//! longer than its time budget, merged nothing, and exited 0. Live files went
//! from 18,860 to 32,765 and writes slowed until a custom-app append waited six
//! minutes behind another writer. The alert only checked that a run succeeded.

use ::airhouse::stats::MaintenanceRun;
use serde::Serialize;

/// Runs in a row with nothing merged before it counts as stopped. The drain
/// runs four times a day, so three is most of a day.
const RUNS_WITHOUT_MERGE: usize = 3;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Compaction {
    /// RFC 3339, the newest run.
    pub last_run_at: String,
    pub last_stop_reason: String,
    pub last_duration_ms: i64,
    /// The newest run that merged at least one file. `None` when no run in the
    /// history Airhouse returned did, which is not the same as never.
    pub last_merged_at: Option<String>,
    /// How many of the newest runs, in a row, merged nothing.
    pub runs_without_merge: usize,
    /// Runs of this tenant in the history Airhouse returned.
    pub runs_seen: usize,
    /// The compactor is not reducing files although there are files to reduce.
    pub stalled: bool,
}

/// `runs` are one tenant's, newest first. `backlog_files` is what Airhouse's
/// own health scan says is waiting to be merged, when it could say.
pub(super) fn for_tenant(
    runs: &[&MaintenanceRun],
    backlog_files: Option<u64>,
) -> Option<Compaction> {
    // A dry run merges nothing by design.
    let real: Vec<&MaintenanceRun> = runs.iter().copied().filter(|r| !r.dry_run).collect();
    let latest = real.first()?;
    let runs_without_merge = real.iter().take_while(|r| r.files_eliminated == 0).count();
    let has_backlog = latest.backlog_files_before > 0 || backlog_files.is_some_and(|b| b > 0);
    Some(Compaction {
        last_run_at: latest.started_at.clone(),
        last_stop_reason: latest.stop_reason.clone(),
        last_duration_ms: latest.duration_ms,
        last_merged_at: real
            .iter()
            .find(|r| r.files_eliminated > 0)
            .map(|r| r.started_at.clone()),
        runs_without_merge,
        runs_seen: real.len(),
        stalled: latest.stop_reason.eq_ignore_ascii_case("stalled")
            || (runs_without_merge >= RUNS_WITHOUT_MERGE && has_backlog),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(started_at: &str, files_eliminated: i64, backlog: i64, stop: &str) -> MaintenanceRun {
        MaintenanceRun {
            tenant: "pokehouse".into(),
            started_at: started_at.into(),
            files_eliminated,
            backlog_files_before: backlog,
            stop_reason: stop.into(),
            ..Default::default()
        }
    }

    fn state(runs: &[MaintenanceRun], backlog: Option<u64>) -> Compaction {
        let refs: Vec<&MaintenanceRun> = runs.iter().collect();
        for_tenant(&refs, backlog).expect("a tenant with runs has a state")
    }

    /// 2026-12-03 as the history recorded it: planning outran the budget, so
    /// every run planned nothing (`backlog_files_before: 0`), merged nothing and
    /// stopped as `Stalled`, while each Job exited 0.
    #[test]
    fn a_run_that_stopped_stalled_is_stalled() {
        let runs = [
            run("2026-12-03T17:30:00Z", 0, 0, "Stalled"),
            run("2026-12-03T11:30:00Z", 0, 0, "Stalled"),
            run("2026-11-29T23:30:00Z", 2500, 9000, "Drained"),
        ];
        let c = state(&runs, None);
        assert!(c.stalled);
        assert_eq!(c.runs_without_merge, 2);
        assert_eq!(c.last_merged_at.as_deref(), Some("2026-11-29T23:30:00Z"));
    }

    /// The same failure when the stop reason does not say so: nothing merged
    /// for three runs while Airhouse's health scan still counts files to merge.
    #[test]
    fn three_runs_without_a_merge_and_a_backlog_is_stalled() {
        let runs = [
            run("2026-12-03T17:30:00Z", 0, 0, "BudgetExhausted"),
            run("2026-12-03T11:30:00Z", 0, 0, "BudgetExhausted"),
            run("2026-12-03T05:30:00Z", 0, 0, "BudgetExhausted"),
        ];
        assert!(state(&runs, Some(14_000)).stalled);
        assert_eq!(state(&runs, Some(14_000)).last_merged_at, None);
        // Without a backlog there is nothing it should have merged.
        assert!(!state(&runs, Some(0)).stalled);
        assert!(!state(&runs, None).stalled);
    }

    /// A small tenant with nothing to compact merges nothing run after run,
    /// and is fine.
    #[test]
    fn nothing_to_merge_is_not_stalled() {
        let runs = [
            run("2026-12-03T17:30:00Z", 0, 0, "Drained"),
            run("2026-12-03T11:30:00Z", 0, 0, "Drained"),
            run("2026-12-03T05:30:00Z", 0, 0, "Drained"),
            run("2026-12-02T23:30:00Z", 0, 0, "Drained"),
        ];
        let c = state(&runs, Some(0));
        assert!(!c.stalled);
        assert_eq!(c.runs_without_merge, 4);
    }

    #[test]
    fn two_quiet_runs_with_a_backlog_is_not_yet_stalled() {
        let runs = [
            run("2026-12-03T17:30:00Z", 0, 400, "BudgetExhausted"),
            run("2026-12-03T11:30:00Z", 0, 400, "BudgetExhausted"),
            run("2026-12-03T05:30:00Z", 120, 520, "BudgetExhausted"),
        ];
        assert!(!state(&runs, Some(400)).stalled);
    }

    #[test]
    fn dry_runs_are_not_counted() {
        let mut dry = run("2026-12-03T17:30:00Z", 0, 400, "DryRun");
        dry.dry_run = true;
        let runs = [dry.clone(), run("2026-12-03T11:30:00Z", 90, 400, "Drained")];
        let c = state(&runs, Some(400));
        assert_eq!(c.last_run_at, "2026-12-03T11:30:00Z");
        assert_eq!(c.runs_without_merge, 0);
        assert_eq!(c.runs_seen, 1);
        assert_eq!(for_tenant(&[&dry], None), None);
    }
}
