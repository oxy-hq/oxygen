//! What the change check reports, in the shapes the checks API serves
//! (`phase2a-contract.md`, "Checks (S7)"). The report is also the analyze run's
//! `TaskOutcome::Done` metadata, so it holds ids, names and verdicts only —
//! never rows.

use agentic_runtime::airway::change_check::{ChangeCheck, ChangeFinding, Verdict};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::changes::ChangedPipeline;
use super::transforms::TransformReport;

/// The analyze run's result: every `.airway.yml` the branch changed against the
/// promoted revision, and what merging each would need.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnalyzeReport {
    /// The staging revision checked.
    pub revision_id: Uuid,
    /// The promoted revision it was checked against, when the workspace had one.
    pub promoted_revision_id: Option<Uuid>,
    pub pipelines: Vec<PipelineReport>,
    /// The automations the branch changed, and whether each is built in the
    /// preview (`auto`) or left to be run by hand (`manual`). Absent from
    /// reports written before phase 2b.
    #[serde(default)]
    pub transforms: Vec<TransformReport>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineReport {
    pub name: String,
    pub file_path: String,
    /// `added` | `modified` | `removed`.
    pub change: String,
    pub verdict: Verdict,
    pub findings: Vec<FindingView>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FindingView {
    /// The finding's name, e.g. `WriteDispositionChanged`.
    pub kind: String,
    pub verdict: Verdict,
    /// One line naming what changed, e.g. `orders: append → merge`.
    pub detail: String,
    /// What production needs after merge; `None` for an additive finding.
    pub prod_action: Option<String>,
}

impl AnalyzeReport {
    /// Pipelines whose verdict is `needs_reset`, whose verdict is `warning`,
    /// and the branch's changed transforms — the badge counts on a preview's
    /// list item.
    pub fn counts(&self) -> (u32, u32, u32) {
        let count = |v: Verdict| self.pipelines.iter().filter(|p| p.verdict == v).count() as u32;
        (
            count(Verdict::NeedsReset),
            count(Verdict::Warning),
            self.transforms.len() as u32,
        )
    }

    /// The run's one-line answer.
    pub fn answer(&self) -> String {
        let (needs_reset, warnings, transforms) = self.counts();
        let pipelines = format!(
            "{} changed pipeline(s): {needs_reset} need Reset schema after merge, {warnings} with warnings",
            self.pipelines.len()
        );
        if transforms == 0 {
            return pipelines;
        }
        format!("{pipelines}, {transforms} changed transform(s)")
    }
}

impl PipelineReport {
    pub fn new(changed: &ChangedPipeline, check: ChangeCheck) -> Self {
        Self {
            name: changed.name.clone(),
            file_path: changed.file_path.clone(),
            change: changed.change().as_str().to_string(),
            verdict: check.verdict,
            findings: check.findings.iter().map(FindingView::from).collect(),
        }
    }
}

impl From<&ChangeFinding> for FindingView {
    fn from(f: &ChangeFinding) -> Self {
        Self {
            kind: f.kind.clone(),
            verdict: f.verdict,
            detail: f.detail.clone(),
            prod_action: f.prod_action.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn transform(name: &str) -> TransformReport {
        TransformReport {
            name: name.to_string(),
            file_path: format!("workflows/{name}.procedure.yml"),
            change: "modified".to_string(),
            build: "auto".to_string(),
            reason: None,
            build_run_id: None,
        }
    }

    fn report(transforms: Vec<TransformReport>) -> AnalyzeReport {
        AnalyzeReport {
            revision_id: Uuid::nil(),
            promoted_revision_id: None,
            pipelines: Vec::new(),
            transforms,
        }
    }

    #[test]
    fn counts_reports_changed_transforms_alongside_pipeline_verdicts() {
        let report = report(vec![transform("je"), transform("reconcile")]);
        assert_eq!(report.counts(), (0, 0, 2));
    }

    #[test]
    fn a_transform_only_branch_answer_names_the_transform_count() {
        let report = report(vec![transform("je"), transform("reconcile")]);
        assert_eq!(
            report.answer(),
            "0 changed pipeline(s): 0 need Reset schema after merge, 0 with warnings, 2 changed transform(s)"
        );
    }

    #[test]
    fn an_answer_with_no_changed_transforms_omits_the_transform_clause() {
        let report = report(Vec::new());
        assert_eq!(
            report.answer(),
            "0 changed pipeline(s): 0 need Reset schema after merge, 0 with warnings"
        );
    }
}
