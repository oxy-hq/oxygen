//! The page path against a real Airhouse: the loader's grant and tables, a
//! page and its replay, a `replace` run's swap, and a reset's fence.

use super::*;

// ── 1. The loader's credential and the tables it creates ────────────────

/// The loader credential is a Writer confined to `[schema, schema_raw]`. It
/// creates the app schema, the ledger and the fence on its first page; with
/// `with_metadata_in_dataset(true)` a `replacing` page creates Airway's
/// metadata tables in the dataset too. It cannot write `main` or another
/// schema.
#[tokio::test]
#[ignore]
async fn smoke_the_scoped_loader_creates_its_tables() {
    let s = Smoke::new("acme-grant").await;
    let cred = airhouse::token_broker()
        .unwrap()
        .mint_for_app_loader(
            s.workspace_id,
            "acme-grant",
            &s.dataset,
            airhouse::DEFAULT_INTERNAL_TTL,
        )
        .await
        .expect("mint the loader");
    eprintln!("loader credential write_schemas = {:?}", cred.write_schemas);
    assert_eq!(
        cred.write_schemas,
        Some(vec![s.dataset.clone(), format!("{}_raw", s.dataset)]),
        "Airhouse echoes the loader's two schemas"
    );

    let c = s.as_loader().await;
    let main = try_exec(&c, "CREATE TABLE main.acme_smoke_probe (a INTEGER)").await;
    eprintln!("loader CREATE TABLE in main: {main:?}");
    assert!(main.is_err(), "the loader cannot write main");
    let other = try_exec(&c, "CREATE SCHEMA app_someone_else").await;
    eprintln!("loader CREATE SCHEMA elsewhere: {other:?}");
    assert!(other.is_err(), "the loader cannot make another schema");

    // An append page, on a dataset that does not exist yet.
    let spec = spec(json!({
        "events": { "disposition": "append" },
        "people": { "disposition": "replacing", "primaryKey": ["id"] }
    }));
    let (source, loader) = (Source::default(), s.loader().await);
    source.push("events", rows(0..3), json!({ "at": 3 }), false);
    source.push("people", rows(0..2), json!({ "at": 2 }), false);
    let run_id = Uuid::new_v4();
    let runs = Runs::new("events", 1, 0);
    let end = s
        .run(
            &spec,
            (&source, &loader, &runs),
            &s.task("acme", "events", run_id, 1, 0),
        )
        .await;
    eprintln!("append page: {end:?}");
    assert!(
        matches!(
            end,
            PageEnd::Committed {
                replayed: false,
                ..
            }
        ),
        "{end:?}"
    );
    for table in [
        "_aw_pipeline_pages",
        "_aw_fence__acme",
        "events",
        "events__tags",
    ] {
        assert!(
            s.table_exists(&s.dataset, table).await,
            "{table} is in the dataset"
        );
    }
    assert_eq!(s.count("events").await, 3);

    // A `replacing` page: the metadata tables go to the dataset, not `main`.
    let end = s
        .run(
            &spec,
            (&source, &loader, &runs),
            &s.task("acme", "people", run_id, 1, 0),
        )
        .await;
    eprintln!("replacing page: {end:?}");
    assert!(
        matches!(
            end,
            PageEnd::RunSucceeded { .. } | PageEnd::Committed { .. }
        ),
        "{end:?}"
    );
    for table in ["_aw_compaction_manifest", "_aw_table_watermarks"] {
        let here = s.table_exists(&s.dataset, table).await;
        eprintln!("{table} in the dataset: {here}");
        assert!(here, "{table} is in the dataset");
    }
    let raw = format!("{}_raw", s.dataset);
    eprintln!("people in {raw}: {}", s.table_exists(&raw, "people").await);
    eprintln!(
        "_aw_fold_superseded in the dataset: {}",
        s.table_exists(&s.dataset, "_aw_fold_superseded").await
    );
}

// ── 2. A page, its replay, and a `replace` run's swap ───────────────────

/// A real page lands once. Handing Airhouse the same page again is
/// `AlreadyLoaded` and writes no row; a crash between the load and the
/// commit replays from the ledger through `run_page` with no second load.
#[tokio::test]
#[ignore]
async fn smoke_a_page_replays_without_a_second_copy() {
    let s = Smoke::new("acme-replay").await;
    let spec = spec(json!({ "events": { "disposition": "append" } }));
    let (source, loader) = (Source::default(), s.loader().await);
    let run_id = Uuid::new_v4();
    let runs = Runs::new("events", 1, 0);
    source.push("events", rows(0..4), json!({ "at": 4 }), true);
    let first = s.task("acme", "events", run_id, 1, 0);
    let end = s.run(&spec, (&source, &loader, &runs), &first).await;
    assert!(
        matches!(
            end,
            PageEnd::Committed {
                replayed: false,
                has_more: true
            }
        ),
        "{end:?}"
    );
    assert_eq!(s.count("events").await, 4);

    let (page, schema) = loader.last.lock().unwrap().clone().unwrap();
    let again = loader.inner.load(&page, &schema).await.expect("the replay");
    eprintln!("the same page again: {again:?}");
    match again {
        PageOutcome::Committed(o) => {
            assert!(matches!(o[0].load, ResourceLoad::AlreadyLoaded(_)), "{o:?}")
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(s.count("events").await, 4, "no second copy");

    // Page 2 loads, then the worker dies before the Postgres commit.
    source.push("events", rows(4..6), json!({ "at": 6 }), false);
    *runs.fail_commit_once.lock().unwrap() = true;
    let second = s.task("acme", "events", run_id, 2, 0);
    let end = s.run(&spec, (&source, &loader, &runs), &second).await;
    eprintln!("page 2, commit lost: {end:?}");
    assert!(
        matches!(
            end,
            PageEnd::Failed(PageFailure {
                retryable: true,
                ..
            })
        ),
        "{end:?}"
    );
    assert_eq!(s.count("events").await, 6);
    // The retry finds the ledger row: no pull (the source is dry), no load.
    let end = s.run(&spec, (&source, &loader, &runs), &second).await;
    eprintln!("page 2, retried: {end:?}");
    assert!(
        matches!(end, PageEnd::RunSucceeded { replayed: true }),
        "{end:?}"
    );
    assert_eq!(s.count("events").await, 6, "no second copy");
    let row = load_resource(
        &s.db,
        s.workspace_id,
        &PipelineRef::new(s.app_id, "production", "acme"),
        "events",
    )
    .await
    .unwrap();
    assert_eq!(row.cursor("events"), Some(json!({ "at": 6 })));
}

/// A `replace` run stages, and its last page swaps the stage in. The
/// second run's swap shows what happens to the table's DuckLake id, which
/// a table watch keys on.
#[tokio::test]
#[ignore]
async fn smoke_a_replace_run_swaps_its_stage_in() {
    let s = Smoke::new("acme-swap").await;
    let spec = spec(json!({ "catalog": { "disposition": "replace" } }));
    let loader = s.loader().await;
    let mut ids = Vec::new();
    for (run_seq, (n_first, n_second)) in [(1_i64, (3, 2)), (2, (1, 1))] {
        let source = Source::default();
        let base = run_seq * 100;
        source.push(
            "catalog",
            rows(base..base + n_first),
            json!({ "p": 2 }),
            true,
        );
        source.push(
            "catalog",
            rows(base + 10..base + 10 + n_second),
            json!({ "p": 3 }),
            false,
        );
        let run_id = Uuid::new_v4();
        let runs = Runs::new("catalog", run_seq, 0);
        let end = s
            .run(
                &spec,
                (&source, &loader, &runs),
                &s.task("acme", "catalog", run_id, 1, 0),
            )
            .await;
        assert!(
            matches!(end, PageEnd::Committed { has_more: true, .. }),
            "{end:?}"
        );
        if run_seq == 2 {
            assert_eq!(
                s.count("catalog").await,
                5,
                "readers see the old table until the swap"
            );
        }
        let end = s
            .run(
                &spec,
                (&source, &loader, &runs),
                &s.task("acme", "catalog", run_id, 2, 0),
            )
            .await;
        eprintln!("run {run_seq} last page: {end:?}");
        assert!(
            matches!(end, PageEnd::RunSucceeded { replayed: false }),
            "{end:?}"
        );
        assert_eq!(s.count("catalog").await, n_first + n_second);
        assert!(!s.table_exists(&s.dataset, "catalog__aw_next").await);
        let id = s.table_id("catalog").await;
        eprintln!("run {run_seq}: catalog has DuckLake table id {id:?}");
        ids.push(id);
    }
    eprintln!(
        "table id across a swap: {:?} -> {:?} ({})",
        ids[0],
        ids[1],
        if ids[0] == ids[1] {
            "kept"
        } else {
            "NEW: a watch on it breaks"
        }
    );
}

// ── 3. A reset raises the fence: a page from before it lands nothing ────

/// A run loads, a reset raises the fence (the phase 2d primitive) and drops
/// the table, then a stale claim from before the reset reaches Airhouse: it
/// is `Superseded` and lands no row, and the table it would have written is
/// not recreated by it with rows. A raise before any page creates the fence
/// table, and a page at the new epoch then loads through Airway's DDL.
#[tokio::test]
#[ignore]
async fn smoke_a_reset_fences_a_stale_page() {
    let s = Smoke::new("acme-reset").await;
    let spec = spec(json!({ "events": { "disposition": "append" } }));
    let (source, loader) = (Source::default(), s.loader().await);
    let run_id = Uuid::new_v4();
    let runs = Runs::new("events", 1, 0);
    source.push("events", rows(0..3), json!({ "at": 3 }), true);
    let end = s
        .run(
            &spec,
            (&source, &loader, &runs),
            &s.task("acme", "events", run_id, 1, 0),
        )
        .await;
    assert!(matches!(end, PageEnd::Committed { .. }), "{end:?}");
    assert_eq!(s.count("events").await, 3);
    let (page, schema) = loader.last.lock().unwrap().clone().unwrap();

    // The reset: raise to epoch 1 and clear the ledger, then drop.
    let fence = s.fence();
    assert_eq!(raise_events(&fence, "acme", 1, true).await, 1);
    fence
        .drop_tables(&["events".into(), "events__tags".into()])
        .await
        .expect("drop the tables");
    assert!(!s.table_exists(&s.dataset, "events").await);

    // A stale claim of page 2 from before the reset (epoch 0, a new load id).
    let mut stale = page.clone();
    stale.resources[0].ledger.load_id = Uuid::new_v4().to_string();
    stale.resources[0].ledger.page_seq = 2;
    let outcome = loader.inner.load(&stale, &schema).await.expect("load");
    eprintln!("stale page after the reset: {outcome:?}");
    assert!(
        matches!(
            outcome,
            PageOutcome::Superseded {
                fence_epoch: 1,
                page_epoch: 0,
                ..
            }
        ),
        "{outcome:?}"
    );
    let recreated = s.table_exists(&s.dataset, "events").await;
    eprintln!("events recreated by the stale page: {recreated}");
    if recreated {
        assert_eq!(s.count("events").await, 0, "no row from before the reset");
    }
    // The page the reset left already raised: a replay of page 1 is refused too.
    let replay = loader.inner.load(&page, &schema).await.expect("load");
    assert!(
        matches!(replay, PageOutcome::Superseded { .. }),
        "{replay:?}"
    );

    a_fresh_fence_admits_its_epoch_and_never_lowers(&fence, &loader, (&page, &schema)).await;
}

/// Raise `pipeline`'s fence for `events` to `epoch`; the epoch written.
async fn raise_events(fence: &AirhouseFence, pipeline: &str, epoch: i64, clear: bool) -> i64 {
    let raise = FenceRaise {
        resource: "events".into(),
        epoch,
    };
    fence.raise(pipeline, &[raise], clear).await.expect("raise")["events"]
}

/// A raise on a pipeline no page ran yet creates the fence, a page at the
/// raised epoch loads through Airway's own DDL, and a lower raise keeps it.
async fn a_fresh_fence_admits_its_epoch_and_never_lowers(
    fence: &AirhouseFence,
    loader: &Recording,
    (page, schema): (&PageLoad, &Schema),
) {
    assert_eq!(raise_events(fence, "fresh", 2, false).await, 2);
    let mut fresh = page.clone();
    fresh.pipeline = "fresh".into();
    fresh.resources[0].epoch = 2;
    fresh.resources[0].ledger.load_id = Uuid::new_v4().to_string();
    let outcome = loader.inner.load(&fresh, schema).await.expect("load");
    eprintln!("page at the raised epoch: {outcome:?}");
    assert!(matches!(outcome, PageOutcome::Committed(_)), "{outcome:?}");
    assert_eq!(
        raise_events(fence, "fresh", 1, false).await,
        2,
        "never lowered"
    );
}
