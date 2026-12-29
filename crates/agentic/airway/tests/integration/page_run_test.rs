//! One page of an app pipeline, step by step (`agentic_airway::pages::run`;
//! pipelines design §5.2), over the real state rows and fake source, loader
//! and run record: the step sequence across resources, the replay after a
//! crash between the load and the commit, the sequence guard, a superseded
//! page (epoch, fence, stage), the state CAS a second claim loses, the page
//! limits, and the swap at the end of a run.
//!
//!   cargo nextest run -p agentic-airway --test integration -E 'test(page_run_test)'

use std::collections::{BTreeMap, VecDeque};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use agentic_airway::pages::key::PipelineRef;
use agentic_airway::pages::run::{
    Commit, PageDeps, PageEnd, PageFailure, PageJob, PageLoader, PageSource, Pulled, RunEnding,
    RunRecord, RunView, run_page,
};
use agentic_airway::pages::state::load_resource;
use agentic_core::pipeline_manifest::PipelineSpec;
use agentic_core::pipeline_task::PipelinePageTask;
use airway::Schema;
use airway::connector::destinations::airhouse::{
    LedgerEntry, PageKey, PageLoad, PageOutcome, ResourceLoad, ResourceOutcome, StageSwap,
    SwapOutcome, page_load_id,
};
use async_trait::async_trait;
use sea_orm::{
    ConnectionTrait, DatabaseBackend, DatabaseConnection, DatabaseTransaction, Statement,
};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::harness::test_db;

// ── Fakes ────────────────────────────────────────────────────────────────

/// A source that hands out queued pages per resource and counts its pulls.
#[derive(Default)]
struct Source {
    pages: Mutex<BTreeMap<String, VecDeque<Pulled>>>,
    pulls: AtomicUsize,
    cursors_seen: Mutex<Vec<Option<Value>>>,
}

impl Source {
    fn with(pages: &[(&str, Vec<Value>, Value, bool)]) -> Self {
        let s = Self::default();
        for (resource, records, cursor, has_more) in pages {
            s.pages
                .lock()
                .unwrap()
                .entry(resource.to_string())
                .or_default()
                .push_back(Pulled {
                    records: records.clone(),
                    cursor: cursor.clone(),
                    has_more: *has_more,
                });
        }
        s
    }
}

#[async_trait]
impl PageSource for Source {
    async fn pull(&self, resource: &str, cursor: Option<&Value>) -> Result<Pulled, PageFailure> {
        self.pulls.fetch_add(1, Ordering::SeqCst);
        self.cursors_seen.lock().unwrap().push(cursor.cloned());
        self.pages
            .lock()
            .unwrap()
            .get_mut(resource)
            .and_then(VecDeque::pop_front)
            .ok_or_else(|| PageFailure::refuse("no_page", "the fake source ran dry"))
    }
}

/// What the fake loader answers a load with.
#[derive(Clone, Copy, PartialEq, Eq)]
enum LoadAnswer {
    Load,
    Fence,
    Stage,
}

type Hook = std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>>;

/// A loader with an in-memory ledger, keyed by load_id as Airhouse's is.
struct Loader {
    ledger: Mutex<BTreeMap<String, LedgerEntry>>,
    loads: Mutex<Vec<String>>,
    /// Each swap, with the tables of the schema it was handed.
    swaps: Mutex<Vec<(StageSwap, Vec<String>)>>,
    answer: Mutex<LoadAnswer>,
    /// Awaited during a load: another claim's commit landing mid-page.
    during_load: Mutex<Option<Hook>>,
}

impl Default for Loader {
    fn default() -> Self {
        Self {
            ledger: Mutex::default(),
            loads: Mutex::default(),
            swaps: Mutex::default(),
            answer: Mutex::new(LoadAnswer::Load),
            during_load: Mutex::default(),
        }
    }
}

#[async_trait]
impl PageLoader for Loader {
    async fn read_ledger(
        &self,
        _pipeline: &str,
        _resource: &str,
        load_id: &str,
    ) -> Result<Option<LedgerEntry>, String> {
        Ok(self.ledger.lock().unwrap().get(load_id).cloned())
    }

    async fn load(&self, page: &PageLoad, _schema: &Schema) -> Result<PageOutcome, String> {
        let hook = self.during_load.lock().unwrap().take();
        if let Some(hook) = hook {
            hook.await;
        }
        let rp = &page.resources[0];
        match *self.answer.lock().unwrap() {
            LoadAnswer::Fence => {
                return Ok(PageOutcome::Superseded {
                    resource: rp.resource.clone(),
                    fence_epoch: rp.epoch + 1,
                    page_epoch: rp.epoch,
                });
            }
            LoadAnswer::Stage => {
                return Ok(PageOutcome::StageNotOwned {
                    resource: rp.resource.clone(),
                    stage_run: Some("newer".into()),
                    page_run: rp.ledger.run_id.clone(),
                });
            }
            LoadAnswer::Load => {}
        }
        self.loads.lock().unwrap().push(rp.ledger.load_id.clone());
        let rows: BTreeMap<String, usize> = rp
            .tables
            .tables
            .iter()
            .map(|(t, rows)| (t.clone(), rows.len()))
            .collect();
        let mut ledger = self.ledger.lock().unwrap();
        if let Some(entry) = ledger.get(&rp.ledger.load_id) {
            return Ok(PageOutcome::Committed(vec![ResourceOutcome {
                resource: rp.resource.clone(),
                load: ResourceLoad::AlreadyLoaded(entry.clone()),
            }]));
        }
        ledger.insert(
            rp.ledger.load_id.clone(),
            LedgerEntry {
                cursor_out: rp.ledger.cursor_out.clone(),
                has_more: rp.ledger.has_more,
                rows: rows.clone(),
            },
        );
        Ok(PageOutcome::Committed(vec![ResourceOutcome {
            resource: rp.resource.clone(),
            load: ResourceLoad::Loaded { rows },
        }]))
    }

    async fn swap(&self, swap: &StageSwap, schema: &Schema) -> Result<SwapOutcome, String> {
        let mut swaps = self.swaps.lock().unwrap();
        let again = swaps
            .iter()
            .any(|(s, _)| s.ledger.load_id == swap.ledger.load_id);
        swaps.push((swap.clone(), schema.tables.keys().cloned().collect()));
        Ok(if again {
            SwapOutcome::AlreadySwapped
        } else {
            SwapOutcome::Swapped {
                installed: vec![swap.resource.clone()],
            }
        })
    }
}

/// An in-memory run record. `commit_in` writes nothing to the transaction,
/// so a commit it refuses leaves only the state save to roll back.
struct Runs {
    view: Mutex<RunView>,
    ended: Mutex<Option<RunEnding>>,
    queued: Mutex<Vec<PipelinePageTask>>,
    fail_commit_once: Mutex<bool>,
    /// Reads that return this view before the live one: a claim that read
    /// the run before another claim committed.
    stale: Mutex<Option<RunView>>,
}

impl Runs {
    fn new(order: &[&str]) -> Self {
        Self {
            view: Mutex::new(RunView {
                live: true,
                run_seq: 7,
                epochs_at_start: order.iter().map(|r| (r.to_string(), 0)).collect(),
                current_resource: order.first().map(|r| r.to_string()),
                current_page_seq: 0,
                pages_done: 0,
                age_secs: 0,
            }),
            ended: Mutex::default(),
            queued: Mutex::default(),
            fail_commit_once: Mutex::new(false),
            stale: Mutex::default(),
        }
    }

    fn ended(&self) -> Option<RunEnding> {
        self.ended.lock().unwrap().clone()
    }
}

#[async_trait]
impl RunRecord for Runs {
    async fn read(&self, _run_id: Uuid) -> Result<Option<RunView>, String> {
        if let Some(stale) = self.stale.lock().unwrap().take() {
            return Ok(Some(stale));
        }
        let mut view = self.view.lock().unwrap().clone();
        view.live = view.live && self.ended().is_none();
        Ok(Some(view))
    }

    async fn commit_in(&self, _txn: &DatabaseTransaction, c: Commit<'_>) -> Result<bool, String> {
        if std::mem::take(&mut *self.fail_commit_once.lock().unwrap()) {
            return Err("the process died between the load and the commit".into());
        }
        if self.ended().is_some() {
            return Ok(false);
        }
        let mut view = self.view.lock().unwrap();
        view.current_resource = c.current_resource;
        view.current_page_seq = c.current_page_seq;
        view.pages_done += 1;
        if let Some(next) = c.next {
            self.queued.lock().unwrap().push(next);
        }
        Ok(true)
    }

    async fn end(&self, _run_id: Uuid, ending: RunEnding) -> Result<(), String> {
        let mut ended = self.ended.lock().unwrap();
        if ended.is_none() {
            *ended = Some(ending);
        }
        Ok(())
    }
}

// ── Fixture ──────────────────────────────────────────────────────────────

fn spec(resources: Value, limits: Option<Value>) -> PipelineSpec {
    let mut v = json!({ "source": "pull-github", "resources": resources });
    if let Some(limits) = limits {
        v["limits"] = limits;
    }
    serde_json::from_value(v).expect("the spec parses")
}

fn two_resources() -> PipelineSpec {
    spec(
        json!({
            "issues": { "disposition": "merge", "primaryKey": ["id"] },
            "pulls": { "disposition": "append" }
        }),
        None,
    )
}

struct Fixture {
    db: DatabaseConnection,
    ws: Uuid,
    first: PipelinePageTask,
    spec: PipelineSpec,
    source: Source,
    loader: Loader,
    runs: Runs,
}

impl Fixture {
    async fn new(spec: PipelineSpec, source: Source) -> Option<Self> {
        let db = test_db().await?;
        let order = spec.resource_order();
        let runs = Runs::new(&order);
        let first = PipelinePageTask {
            app_id: Uuid::new_v4(),
            env: "production".into(),
            pipeline: "github".into(),
            run_id: Uuid::new_v4(),
            resource: order[0].to_string(),
            chunk: 0,
            page_seq: 1,
            epoch: 0,
        };
        Some(Self {
            db,
            ws: Uuid::new_v4(),
            first,
            spec,
            source,
            loader: Loader::default(),
            runs,
        })
    }

    async fn run(&self, task: &PipelinePageTask) -> PageEnd {
        let deps = PageDeps {
            db: &self.db,
            source: &self.source,
            loader: &self.loader,
            runs: &self.runs,
        };
        let job = PageJob {
            workspace_id: self.ws,
            task,
            spec: &self.spec,
        };
        run_page(&deps, &job).await
    }

    fn last_queued(&self) -> PipelinePageTask {
        self.runs
            .queued
            .lock()
            .unwrap()
            .last()
            .cloned()
            .expect("a page was queued")
    }

    fn pipeline(&self) -> PipelineRef {
        PipelineRef::new(self.first.app_id, &self.first.env, &self.first.pipeline)
    }

    async fn cursor(&self, resource: &str) -> Option<Value> {
        load_resource(&self.db, self.ws, &self.pipeline(), resource)
            .await
            .unwrap()
            .cursor(resource)
    }

    async fn bump_row(&self, resource: &str, set: &str) {
        let sql = format!(
            "UPDATE airway_workspace_pipeline_state SET {set} \
              WHERE workspace_id = $1 AND pipeline_name = $2"
        );
        let n = self
            .db
            .execute_raw(Statement::from_sql_and_values(
                DatabaseBackend::Postgres,
                sql,
                [
                    self.ws.into(),
                    self.pipeline().resource_state_name(resource).into(),
                ],
            ))
            .await
            .unwrap()
            .rows_affected();
        assert_eq!(n, 1, "the row exists");
    }
}

fn issue(id: i64) -> Value {
    json!({ "id": id, "title": format!("t{id}"), "labels": [{ "name": "bug" }] })
}

fn three_pages() -> Source {
    Source::with(&[
        (
            "issues",
            vec![issue(1), issue(2)],
            json!({ "since": "a" }),
            true,
        ),
        ("issues", vec![issue(3)], json!({ "since": "b" }), false),
        (
            "pulls",
            vec![json!({ "n": 1 })],
            json!({ "page": 1 }),
            false,
        ),
    ])
}

// ── Tests ────────────────────────────────────────────────────────────────

/// A run walks its resources in name order, a page at a time: each commit
/// saves the cursor the next pull starts from and queues the next page, and
/// the last one ends the run succeeded.
#[tokio::test]
async fn page_run_test_walks_every_resource_and_succeeds() {
    let Some(f) = Fixture::new(two_resources(), three_pages()).await else {
        return;
    };
    let end = f.run(&f.first).await;
    assert_eq!(
        end,
        PageEnd::Committed {
            has_more: true,
            replayed: false
        }
    );
    assert_eq!(f.cursor("issues").await, Some(json!({ "since": "a" })));
    let second = f.last_queued();
    assert_eq!((second.resource.as_str(), second.page_seq), ("issues", 2));

    let end = f.run(&second).await;
    assert_eq!(
        end,
        PageEnd::Committed {
            has_more: false,
            replayed: false
        }
    );
    let third = f.last_queued();
    assert_eq!(
        (third.resource.as_str(), third.page_seq, third.epoch),
        ("pulls", 1, 0)
    );

    let end = f.run(&third).await;
    assert_eq!(end, PageEnd::RunSucceeded { replayed: false });
    assert_eq!(f.runs.ended(), Some(RunEnding::Succeeded));
    assert_eq!(
        f.runs.queued.lock().unwrap().len(),
        2,
        "no page after the last"
    );
    assert_eq!(
        *f.source.cursors_seen.lock().unwrap(),
        vec![None, Some(json!({ "since": "a" })), None],
        "each pull starts from the cursor the last commit saved"
    );
    let loads = f.loader.loads.lock().unwrap().clone();
    assert_eq!(loads.len(), 3);
    assert_eq!(
        loads
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        3,
        "each page has its own load_id: {loads:?}"
    );
    assert!(
        f.loader.swaps.lock().unwrap().is_empty(),
        "no replace resource"
    );
}

/// A crash after the load committed and before the state did: the retry
/// finds the page in the ledger, pulls nothing, loads nothing, and saves the
/// cursor the ledger kept.
#[tokio::test]
async fn page_run_test_replays_from_the_ledger_after_a_crash_before_the_commit() {
    let Some(f) = Fixture::new(two_resources(), three_pages()).await else {
        return;
    };
    *f.runs.fail_commit_once.lock().unwrap() = true;
    let PageEnd::Failed(failure) = f.run(&f.first).await else {
        panic!("the commit failed");
    };
    assert!(failure.retryable, "{failure:?}");
    assert_eq!(f.cursor("issues").await, None, "the state save rolled back");
    assert_eq!(
        f.runs.ended(),
        None,
        "a retryable failure leaves the run going"
    );

    let end = f.run(&f.first).await;
    assert_eq!(
        end,
        PageEnd::Committed {
            has_more: true,
            replayed: true
        }
    );
    assert_eq!(f.source.pulls.load(Ordering::SeqCst), 1, "no second pull");
    assert_eq!(f.loader.loads.lock().unwrap().len(), 1, "no second load");
    assert_eq!(f.cursor("issues").await, Some(json!({ "since": "a" })));
}

/// A page the run has passed (a duplicate delivery) moves nothing.
#[tokio::test]
async fn page_run_test_a_passed_page_is_a_no_op() {
    let Some(f) = Fixture::new(two_resources(), three_pages()).await else {
        return;
    };
    f.run(&f.first).await;
    assert_eq!(f.run(&f.first).await, PageEnd::AlreadyPassed);
    assert_eq!(f.source.pulls.load(Ordering::SeqCst), 1);
    assert_eq!(
        f.runs.queued.lock().unwrap().len(),
        1,
        "nothing queued twice"
    );
}

/// A reset or rewind raised the epoch after the page was queued: the page
/// and its run end superseded, and nothing is pulled.
#[tokio::test]
async fn page_run_test_an_epoch_that_moved_supersedes_the_run() {
    let Some(f) = Fixture::new(two_resources(), three_pages()).await else {
        return;
    };
    f.run(&f.first).await;
    f.bump_row("issues", "epoch = epoch + 1, version = version + 1")
        .await;
    let second = f.last_queued();
    assert_eq!(
        f.run(&second).await,
        PageEnd::Superseded {
            code: "epoch_moved"
        }
    );
    assert!(matches!(f.runs.ended(), Some(RunEnding::Superseded { .. })));
    assert_eq!(f.source.pulls.load(Ordering::SeqCst), 1);
}

/// Airhouse's fence, or a newer run's stage, turns the load away: the run
/// ends superseded and the state does not move.
#[tokio::test]
async fn page_run_test_the_fence_or_the_stage_supersedes_the_run() {
    for (answer, code) in [
        (LoadAnswer::Fence, "fence_raised"),
        (LoadAnswer::Stage, "stage_not_owned"),
    ] {
        let Some(f) = Fixture::new(two_resources(), three_pages()).await else {
            return;
        };
        *f.loader.answer.lock().unwrap() = answer;
        assert_eq!(f.run(&f.first).await, PageEnd::Superseded { code });
        assert!(matches!(f.runs.ended(), Some(RunEnding::Superseded { .. })));
        assert_eq!(f.cursor("issues").await, None);
    }
}

/// Two claims of one page (a lease that ran out mid-page): the one that
/// saves second loses the CAS and ends as the replay it is, leaving the run
/// going.
#[tokio::test]
async fn page_run_test_the_claim_that_loses_the_cas_is_a_replay() {
    let Some(f) = Fixture::new(two_resources(), three_pages()).await else {
        return;
    };
    // The other claim saves the row and moves the run while this one loads.
    let db = f.db.clone();
    let (ws, name) = (f.ws, f.pipeline().resource_state_name("issues"));
    *f.loader.during_load.lock().unwrap() = Some(Box::pin(async move {
        db.execute_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "UPDATE airway_workspace_pipeline_state SET version = version + 1 \
              WHERE workspace_id = $1 AND pipeline_name = $2",
            [ws.into(), name.into()],
        ))
        .await
        .unwrap();
    }));
    // ... and has moved the run past page 1 by the time this one re-reads it.
    *f.runs.stale.lock().unwrap() = Some(f.runs.view.lock().unwrap().clone());
    f.runs.view.lock().unwrap().current_page_seq = 1;
    assert_eq!(f.run(&f.first).await, PageEnd::AlreadyPassed);
    assert_eq!(f.runs.ended(), None, "the run goes on");
}

/// The claim that loses the CAS when the run has not passed its page (the
/// row moved some other way) is retried, never the run's end.
#[tokio::test]
async fn page_run_test_a_lost_cas_the_run_has_not_passed_is_retried() {
    let Some(g) = Fixture::new(two_resources(), three_pages()).await else {
        return;
    };
    g.run(&g.first).await;
    let second = g.last_queued();
    let db = g.db.clone();
    let (ws, name) = (g.ws, g.pipeline().resource_state_name("issues"));
    *g.loader.during_load.lock().unwrap() = Some(Box::pin(async move {
        db.execute_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "UPDATE airway_workspace_pipeline_state SET version = version + 1 \
              WHERE workspace_id = $1 AND pipeline_name = $2",
            [ws.into(), name.into()],
        ))
        .await
        .unwrap();
    }));
    let PageEnd::Failed(failure) = g.run(&second).await else {
        panic!("the loser fails");
    };
    assert_eq!(failure.code, "state_conflict");
    assert!(
        failure.retryable,
        "a CAS conflict is retried, never the run's end"
    );
    assert_eq!(g.runs.ended(), None);
}

/// A page over the pipeline's records limit is refused, and the run fails:
/// a retry would pull the same page.
#[tokio::test]
async fn page_run_test_a_page_over_its_limit_fails_the_run() {
    let spec = spec(
        json!({ "issues": { "disposition": "merge", "primaryKey": ["id"] } }),
        Some(json!({ "recordsPerPage": 2 })),
    );
    let source = Source::with(&[(
        "issues",
        vec![issue(1), issue(2), issue(3)],
        json!(1),
        false,
    )]);
    let Some(f) = Fixture::new(spec, source).await else {
        return;
    };
    let PageEnd::Failed(failure) = f.run(&f.first).await else {
        panic!("the page is refused");
    };
    assert!(!failure.retryable, "{failure:?}");
    assert!(matches!(f.runs.ended(), Some(RunEnding::Failed { .. })));
    assert!(
        f.loader.loads.lock().unwrap().is_empty(),
        "nothing was loaded"
    );
}

/// A `replace` resource's pages carry the run in their load_id, and the end
/// of the run swaps its stage in, once: a replay of the end swaps nothing
/// twice.
#[tokio::test]
async fn page_run_test_a_replace_resource_is_swapped_in_at_the_end() {
    let spec = spec(json!({ "teams": { "disposition": "replace" } }), None);
    let source = Source::with(&[("teams", vec![json!({ "id": 1 })], json!(null), false)]);
    let Some(f) = Fixture::new(spec, source).await else {
        return;
    };
    assert_eq!(
        f.run(&f.first).await,
        PageEnd::RunSucceeded { replayed: false }
    );
    let loads = f.loader.loads.lock().unwrap().clone();
    let key = f.pipeline().pipeline_key();
    let run = f.first.run_id.to_string();
    let page = PageKey::Incremental { cursor_version: 0 };
    assert_eq!(
        loads,
        vec![page_load_id(&key, "teams", 0, &page, Some(&run))],
        "a replace page's load_id names its epoch and its run"
    );
    assert_ne!(loads[0], page_load_id(&key, "teams", 0, &page, None));
    let swaps = f.loader.swaps.lock().unwrap().clone();
    assert_eq!(swaps.len(), 1);
    assert_eq!(swaps[0].0.resource, "teams");
    assert_eq!(swaps[0].0.ledger.key_version, "swap");
    assert_eq!(
        swaps[0].1,
        vec!["teams".to_string()],
        "the swap sees the stage's table"
    );
}

/// A run that is no longer live (ended by a reset, or failed) takes no page.
#[tokio::test]
async fn page_run_test_a_run_no_longer_live_takes_no_page() {
    let Some(f) = Fixture::new(two_resources(), three_pages()).await else {
        return;
    };
    f.runs.view.lock().unwrap().live = false;
    assert_eq!(
        f.run(&f.first).await,
        PageEnd::Superseded {
            code: "run_not_live"
        }
    );
    assert_eq!(f.source.pulls.load(Ordering::SeqCst), 0);
}

/// A backfill page reaches a release that runs incremental pages only.
#[tokio::test]
async fn page_run_test_a_backfill_page_is_refused() {
    let Some(f) = Fixture::new(two_resources(), three_pages()).await else {
        return;
    };
    let chunk = PipelinePageTask {
        chunk: 1,
        ..f.first.clone()
    };
    let PageEnd::Failed(failure) = f.run(&chunk).await else {
        panic!("refused");
    };
    assert_eq!(failure.code, "backfill_not_supported");
}

/// A `replace` page that crashed between its load and its commit: the
/// replay skips the pull, and the end of the run still swaps the stage in,
/// because the page saved its schema before it loaded.
#[tokio::test]
async fn page_run_test_a_replace_replay_still_swaps_its_stage() {
    let spec = spec(json!({ "teams": { "disposition": "replace" } }), None);
    let source = Source::with(&[("teams", vec![json!({ "id": 1 })], json!(null), false)]);
    let Some(f) = Fixture::new(spec, source).await else {
        return;
    };
    *f.runs.fail_commit_once.lock().unwrap() = true;
    let PageEnd::Failed(failure) = f.run(&f.first).await else {
        panic!("the commit failed");
    };
    assert!(failure.retryable);
    let row = load_resource(&f.db, f.ws, &f.pipeline(), "teams")
        .await
        .unwrap();
    let saved: Vec<String> = row
        .schema
        .expect("saved before the load")
        .tables
        .keys()
        .cloned()
        .collect();
    assert_eq!(saved, vec!["teams".to_string()]);
    assert_eq!(row.cursor_version, 0, "the schema save moves no cursor");

    assert_eq!(
        f.run(&f.first).await,
        PageEnd::RunSucceeded { replayed: true }
    );
    assert_eq!(f.source.pulls.load(Ordering::SeqCst), 1, "no second pull");
    let swaps = f.loader.swaps.lock().unwrap().clone();
    assert_eq!(swaps.len(), 1);
    assert_eq!(swaps[0].1, vec!["teams".to_string()]);
}
