use std::collections::BTreeMap;

use chrono::{TimeZone, Utc};
use serde_json::json;

use super::*;

fn spec() -> PipelineSpec {
    serde_json::from_value(json!({
        "source": "pull-github",
        "resources": {
            "pulls": { "disposition": "merge", "primaryKey": ["id"] },
            "issues": { "disposition": "append" }
        }
    }))
    .unwrap()
}

/// Every declared resource is listed in run order, a resource with no state
/// row yet reads as no cursor and nothing landed, and a row of a resource the
/// build no longer declares is not listed.
#[test]
fn resources_follow_the_build_and_carry_only_a_cursor_size() {
    let at = Utc.with_ymd_and_hms(2026, 12, 30, 8, 0, 0).unwrap();
    let rows = BTreeMap::from([
        (
            "issues".to_string(),
            ResourceSummary {
                cursor_bytes: Some(22),
                version: 4,
                epoch: 1,
                cursor_version: 3,
                tables: vec!["issues".into(), "issues__labels".into()],
                updated_at: at,
            },
        ),
        (
            "gone".to_string(),
            ResourceSummary {
                cursor_bytes: None,
                version: 1,
                epoch: 0,
                cursor_version: 0,
                tables: vec![],
                updated_at: at,
            },
        ),
    ]);
    let views = resource_views(&spec(), &rows);
    let names: Vec<&str> = views.iter().map(|v| v.name.as_str()).collect();
    assert_eq!(names, ["issues", "pulls"]);
    assert_eq!(views[0].disposition, "append");
    assert_eq!(
        views[0].cursor,
        CursorView {
            present: true,
            bytes: 22
        }
    );
    assert_eq!(views[0].tables, ["issues", "issues__labels"]);
    assert_eq!(views[0].updated_at, Some(at));
    assert_eq!(views[1].disposition, "merge");
    assert_eq!(
        views[1].cursor,
        CursorView {
            present: false,
            bytes: 0
        }
    );
    assert_eq!((views[1].epoch, views[1].version), (0, 0));
    assert!(views[1].tables.is_empty());
    assert_eq!(views[1].updated_at, None);
}
