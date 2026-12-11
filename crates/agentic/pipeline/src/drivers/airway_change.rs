//! `AirwayRuns::check_change` over `agentic_airway::schema_compat::change`,
//! with the check's answer mapped into `agentic_runtime::airway::change_check`'s
//! mirrors (domain backlog PV-C).

use agentic_airway::schema_compat::{self, Finding, change};
use agentic_runtime::airway::change_check::{
    ChangeCheck, ChangeCheckRequest, ChangeFinding, LiveColumnReads, LiveRead, Verdict,
};
use sea_orm::{DatabaseConnection, DbErr};

/// Run the check, reading the live columns through `live`.
pub(super) async fn check_change(
    db: &DatabaseConnection,
    request: ChangeCheckRequest,
    live: &dyn LiveColumnReads,
) -> Result<Vec<ChangeCheck>, DbErr> {
    let changes = request
        .changes
        .into_iter()
        .map(|c| change::ChangedDefinitions {
            live_def: c.live_def,
            branch_def: c.branch_def,
        })
        .collect();
    let checks = change::check_changes(
        db,
        request.workspace_id,
        changes,
        move |database, dataset| async move {
            Ok(domain_read(live.columns(&database, &dataset).await?))
        },
    )
    .await?;
    Ok(checks.iter().map(mirror_check).collect())
}

fn domain_read(read: LiveRead) -> change::LiveRead {
    match read {
        LiveRead::Columns(columns) => change::LiveRead::Columns(
            columns
                .into_iter()
                .map(|c| schema_compat::LiveColumn {
                    table: c.table,
                    column: c.column,
                    data_type: c.data_type,
                    nullable: c.nullable,
                })
                .collect(),
        ),
        LiveRead::NotRead => change::LiveRead::NotRead,
        LiveRead::Unavailable(reason) => change::LiveRead::Unavailable(reason),
    }
}

/// A pipeline's check as the port carries it.
pub(crate) fn mirror_check(check: &schema_compat::PipelineCheck) -> ChangeCheck {
    ChangeCheck {
        verdict: mirror_verdict(check.verdict),
        findings: check.findings.iter().map(mirror_finding).collect(),
    }
}

/// A finding as the Previews tab shows it, in the airway domain's words.
pub(crate) fn mirror_finding(finding: &Finding) -> ChangeFinding {
    ChangeFinding {
        kind: finding.kind(),
        verdict: mirror_verdict(finding.verdict()),
        detail: finding.detail(),
        prod_action: finding.prod_action().map(str::to_string),
    }
}

pub(crate) fn mirror_verdict(verdict: schema_compat::Verdict) -> Verdict {
    match verdict {
        schema_compat::Verdict::Additive => Verdict::Additive,
        schema_compat::Verdict::Warning => Verdict::Warning,
        schema_compat::Verdict::NeedsReset => Verdict::NeedsReset,
    }
}
