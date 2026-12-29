use serde_json::json;

use super::*;

#[test]
fn a_rewind_body_takes_a_cursor_and_null_clears_it() {
    let body: RewindBody = serde_json::from_value(json!({
        "resources": ["issues"],
        "to": { "cursor": { "since": "2026-01-01" } },
        "force": true
    }))
    .unwrap();
    assert_eq!(body.resources, Some(vec!["issues".to_string()]));
    assert!(body.force);
    let cleared: RewindBody = serde_json::from_value(json!({ "to": { "cursor": null } })).unwrap();
    assert!(cleared.to.cursor.is_null());
    // A date needs the source's `cursorAt` hook, which no source has yet.
    let date = serde_json::from_value::<RewindBody>(json!({ "to": { "date": "2026-01-01" } }));
    assert!(date.is_err());
}

#[test]
fn a_reset_body_is_the_confirmation_alone() {
    let body: ResetBody = serde_json::from_value(json!({ "confirm": "github" })).unwrap();
    assert_eq!(body.confirm, "github");
    assert!(serde_json::from_value::<ResetBody>(json!({})).is_err());
}

/// The audit row names what was asked, never the cursor.
#[test]
fn the_audit_note_never_carries_a_cursor() {
    let note = request_note(&ControlAsk::Rewind {
        resources: vec!["issues".into()],
        cursor: Some(json!({ "token": "secret-ish" })),
        force: false,
    });
    assert_eq!(
        note,
        json!({ "action": "rewind", "resources": ["issues"], "clears_cursor": false, "force": false })
    );
    assert!(!note.to_string().contains("secret-ish"));
}
