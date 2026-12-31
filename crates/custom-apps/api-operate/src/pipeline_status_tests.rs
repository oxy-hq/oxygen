use chrono::TimeZone;
use serde_json::json;

use super::*;

/// The wire shape the CLI and the console read: camelCase, every key
/// present, and a cursor only as its presence and size.
#[test]
fn a_status_serializes_with_every_key_and_no_cursor() {
    let at = Utc.with_ymd_and_hms(2026, 12, 30, 8, 0, 0).unwrap();
    let status = PipelineStatus {
        name: "github".into(),
        source: Some("pull-github".into()),
        problem: None,
        running: false,
        live_runs: vec![],
        last_run: Some(RunView {
            id: Uuid::nil(),
            kind: "incremental".into(),
            trigger: "scheduled".into(),
            status: "failed".into(),
            created_at: at,
            started_at: Some(at),
            finished_at: Some(at),
            pages_done: 3,
            current_resource: Some("issues".into()),
            coalesced_fires: 0,
            rows_by_table: BTreeMap::from([("issues".into(), 120)]),
            error_code: Some("source_failed".into()),
            error_text: Some("HTTP 502".into()),
            last_page_error: Some(PageErrorView {
                code: "source_failed".into(),
                message: Some("HTTP 502".into()),
                resource: Some("issues".into()),
                attempt: Some(6),
                at,
            }),
        }),
        schedule: Some(ScheduleView {
            cron: "0 * * * *".into(),
            timezone: "UTC".into(),
            enabled: true,
            next_run_at: Some(at),
            last_fired_at: None,
            last_error: None,
        }),
        resources: vec![ResourceView {
            name: "issues".into(),
            disposition: "merge".into(),
            cursor: CursorView {
                present: true,
                bytes: 22,
            },
            epoch: 1,
            version: 4,
            tables: vec!["issues".into()],
            updated_at: Some(at),
        }],
    };
    let wire = serde_json::to_value(&status).unwrap();
    assert_eq!(
        wire,
        json!({
            "name": "github",
            "source": "pull-github",
            "problem": null,
            "running": false,
            "liveRuns": [],
            "lastRun": {
                "id": "00000000-0000-0000-0000-000000000000",
                "kind": "incremental",
                "trigger": "scheduled",
                "status": "failed",
                "createdAt": "2026-12-30T08:00:00Z",
                "startedAt": "2026-12-30T08:00:00Z",
                "finishedAt": "2026-12-30T08:00:00Z",
                "pagesDone": 3,
                "currentResource": "issues",
                "coalescedFires": 0,
                "rowsByTable": { "issues": 120 },
                "errorCode": "source_failed",
                "errorText": "HTTP 502",
                "lastPageError": {
                    "code": "source_failed",
                    "message": "HTTP 502",
                    "resource": "issues",
                    "attempt": 6,
                    "at": "2026-12-30T08:00:00Z"
                }
            },
            "schedule": {
                "cron": "0 * * * *",
                "timezone": "UTC",
                "enabled": true,
                "nextRunAt": "2026-12-30T08:00:00Z",
                "lastFiredAt": null,
                "lastError": null
            },
            "resources": [{
                "name": "issues",
                "disposition": "merge",
                "cursor": { "present": true, "bytes": 22 },
                "epoch": 1,
                "version": 4,
                "tables": ["issues"],
                "updatedAt": "2026-12-30T08:00:00Z"
            }]
        })
    );
}
