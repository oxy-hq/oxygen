use std::collections::BTreeMap;

use serde_json::json;

use super::*;

fn names(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

fn rows() -> BTreeMap<String, RowRead> {
    BTreeMap::from([
        (
            "issues".to_string(),
            RowRead {
                epoch: 2,
                tables: names(&["issues", "issues__labels"]),
            },
        ),
        // A resource the manifest no longer declares: its tables are still
        // there.
        (
            "old".to_string(),
            RowRead {
                epoch: 0,
                tables: names(&["old"]),
            },
        ),
    ])
}

fn raise(resource: &str, epoch: i64) -> FenceRaise {
    FenceRaise {
        resource: resource.to_string(),
        epoch,
    }
}

#[test]
fn a_reset_touches_every_declared_resource_and_every_row() {
    let p = plan(&ControlAction::Reset, &names(&["issues", "pulls"]), &rows()).unwrap();
    // A resource with no row goes to 1, a row to its epoch + 1.
    assert_eq!(
        p.raises,
        vec![raise("issues", 3), raise("old", 1), raise("pulls", 1)]
    );
    assert!(p.clear_ledger);
    // Every table a row names, with its `replace` stage.
    assert_eq!(
        p.drop_tables,
        names(&[
            "issues",
            "issues__aw_next",
            "issues__labels",
            "issues__labels__aw_next",
            "old",
            "old__aw_next",
        ])
    );
}

#[test]
fn a_rewind_touches_the_named_resources_and_drops_nothing() {
    let rewind = |resources: &[&str]| ControlAction::Rewind {
        resources: names(resources),
        cursor: Some(json!({ "since": "2026-01-01" })),
    };
    let declared = names(&["issues", "pulls"]);
    let p = plan(&rewind(&["pulls"]), &declared, &rows()).unwrap();
    assert_eq!(p.raises, vec![raise("pulls", 1)]);
    assert!(!p.clear_ledger);
    assert!(p.drop_tables.is_empty());
    // None named: every declared resource, and not a row the manifest dropped.
    let p = plan(&rewind(&[]), &declared, &rows()).unwrap();
    assert_eq!(p.raises, vec![raise("issues", 3), raise("pulls", 1)]);
    // A name the manifest does not declare is refused before anything runs.
    assert_eq!(
        plan(&rewind(&["old"]), &declared, &rows()),
        Err(PlanError::UnknownResource("old".to_string()))
    );
}

#[test]
fn a_rewound_state_holds_only_its_resource_with_the_new_cursor() {
    let mut state = PipelineState::default();
    for (r, c) in [("issues", 5), ("pulls", 9)] {
        let one = super::super::state::with_cursor(&PipelineState::default(), r, json!(c));
        state.resource_states.extend(one.resource_states);
    }
    let set = rewound_state(&state, "issues", Some(&json!(1)));
    assert_eq!(set.resource_states.len(), 1);
    assert_eq!(
        set.resource_states["issues"].custom[CONNECTOR_STATE_KEY],
        json!(1)
    );
    // No cursor clears it: the next page starts from the source's default.
    let cleared = rewound_state(&state, "issues", None);
    assert!(
        !cleared.resource_states["issues"]
            .custom
            .contains_key(CONNECTOR_STATE_KEY)
    );
}
