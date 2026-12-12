//! `oxy_oltp::decision_live` against a provisioned tenant: live values and hand overrides
//! are kept apart, so setting and clearing an override leaves the live value it held
//! fixed, and an app removes only the rows it wrote.
//!
//! Run with: `cargo nextest run -p oxy-workspace-runtime --test integration -E 'test(decision_live_store)'`

use oxy_oltp::decision_live::{self, LiveChange, LiveKey, LiveKind, LiveValue};
use serde_json::json;
use uuid::Uuid;

use crate::oltp_provisioner::with_fx;

fn row(entity: &str, parameter: &str, value: i64, app: &str) -> LiveValue {
    LiveValue {
        entity: entity.into(),
        parameter: parameter.into(),
        value: json!(value),
        owner_app: app.into(),
        updated_at: None,
    }
}

/// The rows as `(entity, parameter, value, owner)`, ignoring when they were written.
fn plain(rows: &[LiveValue]) -> Vec<(String, String, serde_json::Value, String)> {
    rows.iter()
        .map(|r| {
            (
                r.entity.clone(),
                r.parameter.clone(),
                r.value.clone(),
                r.owner_app.clone(),
            )
        })
        .collect()
}

#[tokio::test]
async fn overrides_are_kept_apart_from_live_values_and_removed_only_by_their_writer() {
    with_fx(|fx| async move {
        fx.provisioner
            .provision(fx.org_id)
            .await
            .expect("provision");
        let (db, org, ws) = (&fx.db, fx.org_id, Uuid::new_v4());
        let at = |kind| LiveKey {
            org_id: org,
            workspace_id: ws,
            decision: "fbm",
            kind,
        };
        let (value, hold) = (LiveKind::Value, LiveKind::Override);

        decision_live::write(db, at(value), &[row("a", "cover", 5, "reorder")])
            .await
            .expect("write a live value");
        decision_live::write(db, at(hold), &[row("a", "cover", 9, "reorder")])
            .await
            .expect("write an override");
        let values = decision_live::read(db, at(value))
            .await
            .expect("read values");
        let overrides = decision_live::read(db, at(hold))
            .await
            .expect("read overrides");
        assert_eq!(plain(&values), plain(&[row("a", "cover", 5, "reorder")]));
        assert_eq!(plain(&overrides), plain(&[row("a", "cover", 9, "reorder")]));
        assert!(
            values[0].updated_at.is_some(),
            "a read says when the row was written"
        );

        // Another app cannot clear `reorder`'s override.
        let keys = [("a".to_string(), "cover".to_string())];
        let n = decision_live::remove(db, at(hold), &keys, "ads")
            .await
            .expect("remove");
        assert_eq!(n, 0);
        let n = decision_live::remove(db, at(hold), &keys, "reorder")
            .await
            .expect("remove");
        assert_eq!(n, 1);
        assert!(decision_live::read(db, at(hold)).await.unwrap().is_empty());
        // The live value the override held fixed is still there.
        let values = decision_live::read(db, at(value)).await.unwrap();
        assert_eq!(plain(&values), plain(&[row("a", "cover", 5, "reorder")]));

        fx.cleanup().await;
    })
    .await;
}

/// One `setLiveParameters` call lands whole or not at all: when its last statement fails
/// (here an override the store rejects, as a dropped connection would), the values written
/// before it in the same call are rolled back, and the rows it meant to remove are still there.
#[tokio::test]
async fn a_call_that_fails_part_way_writes_nothing() {
    with_fx(|fx| async move {
        fx.provisioner
            .provision(fx.org_id)
            .await
            .expect("provision");
        let (db, org, ws) = (&fx.db, fx.org_id, Uuid::new_v4());
        let at = |kind| LiveKey {
            org_id: org,
            workspace_id: ws,
            decision: "fbm",
            kind,
        };
        let (value, hold) = (LiveKind::Value, LiveKind::Override);
        decision_live::write(db, at(value), &[row("a", "cover", 5, "reorder")])
            .await
            .expect("write a live value");

        let stale = [("a".to_string(), "cover".to_string())];
        let change = LiveChange {
            values: &[row("b", "cover", 7, "reorder")],
            // Postgres TEXT cannot hold a NUL byte, so this insert fails after the rest ran.
            overrides: &[row("c\0", "cover", 9, "reorder")],
            remove_values: &stale,
            remove_overrides: &[],
        };
        decision_live::apply(db, (org, ws, "fbm"), change, "reorder")
            .await
            .expect_err("the store rejects the override");

        let values = decision_live::read(db, at(value)).await.unwrap();
        assert_eq!(
            plain(&values),
            plain(&[row("a", "cover", 5, "reorder")]),
            "nothing of the failed call landed"
        );
        assert!(decision_live::read(db, at(hold)).await.unwrap().is_empty());

        fx.cleanup().await;
    })
    .await;
}
