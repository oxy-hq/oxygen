//! `observe: exact` worlds score with the built-in module and need no build; a module world
//! without one is `NoBuild`.

use super::*;
use oxy_airdynamic::observation::BuiltinModule;
use oxy_airdynamic::ports::module::{ModuleCall, WorldContext};

fn exact_def() -> WorldDef {
    parse_world(&TOY.replace("module: ./toy.world.ts", "observe: exact")).unwrap()
}

/// The stack at `NOW` whose ledger holds no build, with the toy world compiled as `def`.
fn unbuilt(def: WorldDef) -> Stack {
    let mut s = Stack::new(None);
    let ledger = Arc::new(FakeLedger::new(s.clock.clone(), "rev-1", None));
    s.ledger = Arc::new(TracedLedger::new(ledger, s.trace.clone()));
    s.definitions.insert(
        WS,
        CompiledWorld {
            def,
            revision: Arc::from("rev-1"),
            schema_hash: [9; 16],
        },
    );
    s
}

#[tokio::test]
async fn exact_world_scores_with_builtin() {
    let s = unbuilt(exact_def());
    s.record_pusher().await;
    s.observe(&DAY_101);
    let stamp = s.run().await.unwrap();
    assert_eq!(stamp.module_build, "builtin");
    let scored = s.fake_store().scored(WS, "toy");
    assert_eq!(scored[&pid("units")], (CensorKind::Exact, exact(15.0)));
    assert_eq!(scored[&pid("size")], (CensorKind::Exact, exact(15.0)));
    let run = s.run_ref("run-0001");
    let summary = s.ledger.inner.check_rows(&run);
    let missing: Vec<u64> = summary
        .check
        .iter()
        .zip(&summary.count)
        .filter(|(c, _)| **c == CheckCode::Missing)
        .map(|(_, n)| *n)
        .collect();
    assert_eq!(missing, [1], "{summary:?}");
}

#[tokio::test]
async fn module_world_without_build_is_no_build() {
    let s = unbuilt(def());
    s.observe(&DAY_101);
    let err = s.run().await.unwrap_err();
    assert!(
        matches!(&err, RunError::NoBuild { world } if &**world == "toy"),
        "{err:?}"
    );
    assert!(!err.retryable());
    assert_eq!(
        err.to_string(),
        "world toy has no production build: publish one with `oxyc airdynamic publish`"
    );
    assert!(s.fake_store().appended().is_empty());
    assert!(s.fake_store().committed_runs().is_empty());
    s.ledger.inner.expire();
    let ClaimOutcome::Claimed(c) = s.ledger.inner.claim(&job()).await.unwrap() else {
        panic!("the lease expired");
    };
    assert_eq!(c.watermark, None, "the watermark did not move");
}

#[tokio::test]
async fn builtin_marks_unsettled_past_settled_through() {
    let def = exact_def();
    let b = ModuleBuild::builtin([0; 16]);
    let call = ModuleCall {
        def: &def,
        build: &b,
        cx: WorldContext {
            params: Default::default(),
            stage: Arc::from("daily"),
            seed: 0,
            settled_through: 104,
        },
    };
    let cols = [
        ("sales.units", Column::F64(vec![Some(3.0), Some(4.0), None])),
        ("sales.any", Column::F64(vec![Some(1.0); 3])),
        ("sales.size", Column::F64(vec![Some(2.0); 3])),
        ("po.requested", Column::F64(vec![Some(1.0); 3])),
    ];
    let rows = StageRows {
        entity: vec![Arc::from("A"); 3],
        t: vec![104, 105, 104],
        columns: cols.into_iter().map(|(k, c)| (k.to_string(), c)).collect(),
    };
    let out = BuiltinModule.observe(&call, &rows, None).await.unwrap();
    let units: Vec<_> = (0..out.t.len())
        .filter(|&i| out.target[i] == TargetId::from("units"))
        .map(|i| (out.t[i], out.lo[i], out.hi[i], out.kind[i]))
        .collect();
    let inf = f64::INFINITY;
    assert_eq!(
        units,
        [
            (104, 3.0, 3.0, CensorKind::Exact),
            (105, 4.0, 4.0, CensorKind::Unsettled),
            (104, -inf, inf, CensorKind::Missing),
        ]
    );
}
