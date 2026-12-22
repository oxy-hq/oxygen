use oxy_decision_wire::typed::decode_typed;
use oxy_surface_core::airdynamic_seam::{OpenWorldModule, WORLD_MODULE_PATH, WorldModuleHost};
use oxy_surface_core::decision_seam::DecisionHostError;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::WorldHost;
use crate::decision::transport::{AnswerHeader, BatchBuilder};

const MODULE: &str = "export function observe(rows, cx) {\n  return { length: rows.length, series: rows.store, t: rows.t, target: Array.from({ length: rows.length }, () => 'units'), lo: rows.units, hi: new Float64Array(rows.length).fill(Infinity), kind: new Uint8Array(rows.length) };\n}\n";

fn request(store_key: Uuid) -> OpenWorldModule {
    OpenWorldModule {
        store_key,
        build_id: "w1".into(),
        seed: 7,
        heap_mb: 64,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn world_host_refuses_a_missing_artifact() {
    let dir = tempfile::tempdir().unwrap();
    // SAFETY: set before any build-store call, in a process of its own (nextest).
    unsafe {
        std::env::remove_var(oxy_custom_apps::build_store::BUCKET_VAR);
        std::env::set_var("OXY_STATE_DIR", dir.path());
    }
    let missing = WorldHost::new().open(request(Uuid::new_v4())).await;
    assert!(matches!(
        missing,
        Err(DecisionHostError::ArtifactMissing(_))
    ));
}

#[tokio::test(flavor = "multi_thread")]
async fn world_host_opens_and_calls_observe() {
    let dir = tempfile::tempdir().unwrap();
    // SAFETY: as above.
    unsafe {
        std::env::remove_var(oxy_custom_apps::build_store::BUCKET_VAR);
        std::env::set_var("OXY_STATE_DIR", dir.path());
    }
    let store_key = Uuid::new_v4();
    let files = vec![(WORLD_MODULE_PATH.to_string(), MODULE.as_bytes().to_vec())];
    oxy_custom_apps::build_store::put_build(store_key, "w1", files)
        .await
        .expect("the build is stored");

    let opened = WorldHost::new()
        .open(request(store_key))
        .await
        .unwrap_or_else(|e| panic!("the world opens: {e}"));
    assert_eq!(
        opened.module_hash,
        hex::encode(Sha256::digest(MODULE.as_bytes()))
    );

    let mut b = BatchBuilder::new(0.0, 2);
    b.column("rows", "units", &[1.0, 2.0])
        .typed_dict("rows", "store", &[Some("a"), Some("b")])
        .typed_i32("rows", "t", &[10, 11]);
    let (header, data) = b.finish();
    let mut header: Value = serde_json::from_str(&header).unwrap();
    header["world"] = json!({
        "cx": { "params": {}, "seed": 1, "stage": "backfill", "settledThrough": 0 },
        "args": [{ "frame": "rows" }, { "cx": true }],
    });
    let mut session = opened.session;
    let (answer, buf) = session
        .call("observe", header.to_string(), data)
        .expect("observe answers");
    let parsed: AnswerHeader = serde_json::from_str(&answer).unwrap();
    let typed = decode_typed(&parsed.typed, &buf).expect("typed columns decode");
    assert_eq!(
        typed["out"]["t"],
        oxy_decision_wire::typed::TypedColumn::I32(vec![10, 11])
    );
}
