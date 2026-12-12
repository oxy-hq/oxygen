use super::*;
use crate::walker::{FileKind, discover};
use std::fs;
use tempfile::TempDir;

pub(super) fn write(root: &Path, rel: &str, content: &str) {
    let path = root.join(rel);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, content).unwrap();
}

#[test]
fn staging_kind_round_trips_and_is_never_promotable() {
    for k in [
        RevisionKind::Main,
        RevisionKind::Draft,
        RevisionKind::Staging,
    ] {
        assert_eq!(RevisionKind::parse(k.as_str()), Some(k));
    }
    assert_eq!(RevisionKind::Staging.as_str(), "staging");
    assert!(RevisionKind::Main.is_promotable());
    assert!(!RevisionKind::Draft.is_promotable());
    assert!(!RevisionKind::Staging.is_promotable());
    assert_eq!(RevisionKind::parse("bogus"), None);
}

#[test]
fn a_main_compile_never_reuses_a_staging_row() {
    // The idempotent short-circuit may promote what it reuses; a main
    // compile reusing a staging row would promote a branch head.
    assert_eq!(RevisionKind::Main.reusable_kinds(), &["main"]);
    // A staging compile may reuse either: a pin reads rows by id.
    assert_eq!(RevisionKind::Staging.reusable_kinds(), &["staging", "main"]);
    assert!(RevisionKind::Draft.reusable_kinds().is_empty());
}

#[tokio::test]
async fn a_duplicate_of_another_kind_keeps_its_message_prefix() {
    // The extraction must not change what existing kinds already said.
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    write(root, "agents/a.agentic.yml", "name: foo\n");
    write(root, "agents/b.agentic.yml", "name: foo\n");
    let batch = compile_files(
        &discover(root).unwrap(),
        AutomationRefusals {
            retired_steps: false,
            workspace_writes: false,
            classic_agents: false,
        },
    )
    .await;
    assert_eq!(batch.failures.len(), 1, "{:?}", batch.failures);
    let f = &batch.failures[0];
    assert!(
        f.message
            .starts_with("duplicate identifier 'agent:foo' for this entity kind"),
        "{}",
        f.message
    );
    assert!(f.message.contains("agents/a.agentic.yml"), "{}", f.message);
}

#[tokio::test]
async fn reconcile_yml_compiles_to_reconcile_row() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    write(root, "reconcile.yml", "checks: []\n");
    let files = discover(root).unwrap();
    let file = files
        .iter()
        .find(|f| matches!(f.kind, FileKind::ReconcileConfig))
        .unwrap();
    let rows = compile_one(file).await.unwrap();
    assert_eq!(rows.len(), 1);
    match &rows[0] {
        CompiledRow::ReconcileConfig(c) => {
            assert!(c.definition.get("checks").unwrap().is_array());
        }
        other => panic!("expected ReconcileConfig, got {:?}", other),
    }
}

const DECISION_BODY: &str = "name: bmg_walkthrough
module: functions/bmg.decision.ts
entities: { topic: fba_canada_reorder, key: sku }
horizon: { step: day, length: 6 }
scenarios: 1
seed: 42
inputs:
  demand: { source: custom }
state:
  warehouse: int
  fba: int
  fbm_listed: int
  in_transit: delay
policies:
  - export: shipPolicy
  - export: fbmPolicy
causal:
  returning:
    driver: outputs.unmet
    affects: demand
    lag: 1
    form: add
    source: assumed
    coefficient: 0.625
outputs: [sold_fba, sold_fbm, unmet]
business_logic:
  - \"fbm_listed = action.fbm_listed\"
  - \"warehouse -= ship;  in_transit.schedule(ship, after: 4)\"
  - \"sold_fba = min(demand, fba);  fba -= sold_fba\"
  - \"fbm_demand = demand - sold_fba\"
  - \"sold_fbm = min(fbm_demand, fbm_listed, warehouse);  warehouse -= sold_fbm;  fbm_listed -= sold_fbm\"
  - \"unmet = fbm_demand - sold_fbm\"
  - \"fba += in_transit.arrive()\"
metrics:
  sold: { sum: \"sold_fba + sold_fbm\" }
  lost: { sum: \"unmet * (1 - causal.returning)\" }
  stockout_days: { count_steps: \"unmet > 0\" }
goal:
  maximize: \"p50(sold)\"
";

const CONTROL: &str = "parameters:
  share: { type: number, min: 0, max: 1, default: 0.75 }
  cover_min: { type: int, min: 1, max: 7, default: 3 }
  ship_qty: { type: int, min: 0, max: 500, default: 100 }
  ship_below_cover: { type: int, min: 1, max: 30, default: 7 }
";

pub(super) fn decision_file(parameters: &str) -> String {
    format!("parameters:\n{parameters}\n{DECISION_BODY}")
}

pub(super) fn by_schema(search: &str) -> String {
    decision_file(&format!("  schema: bmg.control.yml\n  search:\n{search}"))
}

pub(super) async fn compile_workspace_files(root: &Path) -> CompileBatch {
    let files = discover(root).unwrap();
    compile_files(
        &files,
        AutomationRefusals {
            retired_steps: false,
            workspace_writes: false,
            classic_agents: false,
        },
    )
    .await
}

#[test]
fn discovers_decision_and_control_files() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    write(root, "decisions/bmg.decision.yml", "name: bmg");
    write(root, "decisions/bmg.control.yml", "parameters: {}");
    let kinds: Vec<_> = discover(root)
        .unwrap()
        .into_iter()
        .map(|f| (f.rel_path, f.kind))
        .collect();
    assert!(kinds.contains(&("decisions/bmg.decision.yml".into(), FileKind::Decision)));
    assert!(kinds.contains(&("decisions/bmg.control.yml".into(), FileKind::ControlSchema)));
}

#[tokio::test]
async fn decision_row_carries_app_and_definition() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    write(root, "decisions/bmg.control.yml", CONTROL);
    write(
        root,
        "decisions/bmg.decision.yml",
        &by_schema("    share: { min: 0.5 }"),
    );
    let batch = compile_workspace_files(root).await;
    assert!(batch.failures.is_empty(), "{:?}", batch.failures);
    let d = batch
        .rows
        .iter()
        .find_map(|r| match r {
            CompiledRow::Decision(d) => Some(d),
            _ => None,
        })
        .expect("a decision row");
    assert_eq!(d.name, "bmg_walkthrough");
    assert_eq!(d.file_sha256.len(), 64);
    assert_eq!(d.file_path, "decisions/bmg.decision.yml");
    assert_eq!(d.definition["goal"]["maximize"], "p50(sold)");
    assert!(batch.rows.iter().any(|r| matches!(
        r,
        CompiledRow::ControlSchema(c) if c.file_path == "decisions/bmg.control.yml"
    )));
}

#[tokio::test]
async fn widening_is_a_compile_failure() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    write(root, "decisions/bmg.control.yml", CONTROL);
    write(
        root,
        "decisions/bmg.decision.yml",
        &by_schema("    ship_qty: { max: 900 }"),
    );
    let batch = compile_workspace_files(root).await;
    assert!(
        batch
            .rows
            .iter()
            .all(|r| !matches!(r, CompiledRow::Decision(_)))
    );
    let f = batch.problems.first().expect("a reported problem");
    assert_eq!(f.path, "decisions/bmg.decision.yml");
    assert!(matches!(f.kind, FailureKind::Validation));
    for want in ["ship_qty", "max", "900"] {
        assert!(f.message.contains(want), "{want}: {}", f.message);
    }
}

#[tokio::test]
async fn a_missing_control_file_names_the_path() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    write(
        root,
        "decisions/bmg.decision.yml",
        &by_schema("    share: { min: 0.5 }"),
    );
    let batch = compile_workspace_files(root).await;
    let f = batch.problems.first().expect("a reported problem");
    assert!(f.message.contains("bmg.control.yml"), "{}", f.message);
}

#[tokio::test]
async fn an_inline_decision_needs_no_control_file() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    write(
        root,
        "bmg.decision.yml",
        &decision_file("  share: { type: number, min: 0, max: 1, default: 0.75 }"),
    );
    let batch = compile_workspace_files(root).await;
    assert!(batch.failures.is_empty(), "{:?}", batch.failures);
}

#[tokio::test]
async fn a_test_yml_compiles_to_a_row_keyed_by_path_and_a_stray_one_to_none() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    write(
        root,
        "tests/sales.agentic.test.yml",
        "cases:\n  - prompt: p\n    expected: e\n",
    );
    write(root, "tests/mirror.agent.test.yml", "name: t\n");
    write(root, "tests/broken.test.yml", "cases: [\n");
    let files = discover(root).unwrap();
    let tests: Vec<_> = files
        .iter()
        .filter(|f| matches!(f.kind, FileKind::EvalTest))
        .collect();
    assert_eq!(tests.len(), 3, "every .test.yml is discovered");
    let mut rows = Vec::new();
    for file in tests {
        rows.extend(compile_one(file).await.expect("never a compile failure"));
    }
    assert_eq!(rows.len(), 1, "only the file with cases compiles");
    match &rows[0] {
        CompiledRow::EvalTest(t) => {
            assert_eq!(t.file_path, "tests/sales.agentic.test.yml");
            assert!(t.definition.get("cases").unwrap().is_array());
        }
        other => panic!("expected EvalTest, got {other:?}"),
    }
}

#[tokio::test]
async fn simulation_yml_compiles_to_a_named_row() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    write(
        root,
        "simulations/confounded.simulation.yml",
        "name: confounded_marketing\nseed: 7\nperiods: 40\n",
    );
    let files = discover(root).unwrap();
    let file = files
        .iter()
        .find(|f| matches!(f.kind, FileKind::Simulation))
        .unwrap();
    let rows = compile_one(file).await.unwrap();
    assert_eq!(rows.len(), 1);
    match &rows[0] {
        CompiledRow::Simulation(s) => {
            assert_eq!(s.name, "confounded_marketing");
            assert_eq!(s.file_path, "simulations/confounded.simulation.yml");
            assert_eq!(s.definition.get("periods").unwrap(), 40);
        }
        other => panic!("expected Simulation, got {other:?}"),
    }
}

#[tokio::test]
async fn a_nameless_simulation_derives_its_name_from_the_path() {
    // Without the `.simulation.yml` strip, the fallback would leave the
    // literal `.simulation` on the identifier and the run's reference to
    // its world would not match what a list returned.
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    write(root, "worlds/flat_budget.simulation.yml", "seed: 1\n");
    let files = discover(root).unwrap();
    let file = files
        .iter()
        .find(|f| matches!(f.kind, FileKind::Simulation))
        .unwrap();
    match &compile_one(file).await.unwrap()[0] {
        CompiledRow::Simulation(s) => assert_eq!(s.name, "worlds/flat_budget"),
        other => panic!("expected Simulation, got {other:?}"),
    }
}

#[tokio::test]
async fn compile_one_yaml_failure_returns_structured_error() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    write(
        root,
        "agents/broken.agentic.yml",
        "this: is: invalid: yaml:\n",
    );
    let files = discover(root).unwrap();
    let file = files
        .iter()
        .find(|f| matches!(f.kind, FileKind::AgenticAgent))
        .unwrap();
    let err = compile_one(file).await.unwrap_err();
    assert!(matches!(err.kind, FailureKind::Yaml));
    assert_eq!(err.path, "agents/broken.agentic.yml");
}

/// With the refusal on, it reaches the revision: the file becomes a
/// `Validation` failure naming the step, so the revision is not promoted.
/// Off, the same file compiles (the runtime ignores the keys).
#[test]
fn an_automation_with_a_retired_step_feature_fails_the_file() {
    for (rel, body, expect) in [
        (
            "procedures/export.automation.yml",
            "tasks:\n  - name: dump\n    type: formatter\n    template: x\n    export:\n      path: out/x.txt\n      format: txt\n",
            "`export:`",
        ),
        (
            "procedures/cache.procedure.yml",
            "tasks:\n  - name: gen\n    type: formatter\n    template: x\n    cache:\n      path: out/x.sql\n",
            "`cache:`",
        ),
        (
            "procedures/builder.automation.yml",
            "tasks:\n  - name: edit\n    type: agent\n    agent_ref: __builder__\n    prompt: p\n",
            "__builder__",
        ),
    ] {
        let dir = TempDir::new().unwrap();
        write(dir.path(), rel, body);
        let files = discover(dir.path()).unwrap();
        let file = files
            .iter()
            .find(|f| matches!(f.kind, FileKind::Automation(_)))
            .unwrap();
        let FileKind::Automation(kind) = file.kind else {
            unreachable!()
        };
        let err = compile_automation(file, body, kind, true, false).unwrap_err();
        assert!(matches!(err.kind, FailureKind::Validation), "{rel}");
        assert_eq!(err.path, rel);
        assert!(err.message.contains(expect), "{rel}: {}", err.message);

        let rows = compile_automation(file, body, kind, false, false)
            .unwrap_or_else(|e| panic!("{rel} with the refusal off: {}", e.message));
        assert!(matches!(rows[..], [CompiledRow::Automation(_)]), "{rel}");
    }
}

/// Every automation the repository ships (the embedded demo project that
/// seeds each new Demo workspace, the examples, the integration fixture)
/// must clear the refusal. A shipped file that does not fails the first
/// compile of every workspace created from it.
#[test]
fn every_shipped_automation_clears_the_refusal() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .find(|p| p.join("Cargo.lock").is_file())
        .expect("a Cargo.lock above this crate");
    let mut checked = 0;
    for dir in ["demo_project", "examples", "tests/fixtures"] {
        let root = repo.join(dir);
        for file in discover(&root).unwrap() {
            if !matches!(file.kind, FileKind::Automation(_)) {
                continue;
            }
            let text = fs::read_to_string(&file.abs_path).unwrap();
            let value: Value = serde_yaml::from_str(&text)
                .unwrap_or_else(|e| panic!("{dir}/{}: {e}", file.rel_path));
            assert_eq!(
                crate::automation_check::failure_message(&value),
                None,
                "{dir}/{}",
                file.rel_path
            );
            checked += 1;
        }
    }
    // A floor, so a moved directory cannot turn this into a test of nothing.
    assert!(checked >= 10, "only {checked} shipped automations found");
}

#[tokio::test]
async fn an_automation_without_them_still_compiles() {
    let dir = TempDir::new().unwrap();
    write(
        dir.path(),
        "procedures/ok.automation.yml",
        "name: ok\ntasks:\n  - name: say\n    type: formatter\n    template: hi\n",
    );
    let files = discover(dir.path()).unwrap();
    let file = files
        .iter()
        .find(|f| matches!(f.kind, FileKind::Automation(_)))
        .unwrap();
    let rows = compile_one(file).await.unwrap();
    assert!(matches!(rows[0], CompiledRow::Automation(_)));
}

#[tokio::test]
async fn compile_one_verified_query_records_sha256() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    write(root, "queries/top.sql", "SELECT 1\n");
    let files = discover(root).unwrap();
    let file = files
        .iter()
        .find(|f| matches!(f.kind, FileKind::VerifiedQuery))
        .unwrap();
    let rows = compile_one(file).await.unwrap();
    match &rows[0] {
        CompiledRow::VerifiedQuery(q) => {
            assert_eq!(q.file_path, "queries/top.sql");
            assert_eq!(q.content, "SELECT 1\n");
            // sha256("SELECT 1\n") — sanity check, not pinned.
            assert_eq!(q.content_sha256.len(), 64);
            assert!(q.content_sha256.chars().all(|c| c.is_ascii_hexdigit()));
        }
        other => panic!("expected VerifiedQuery, got {:?}", other),
    }
}

/// The body is carried verbatim with its hash, and a document nobody
/// references is not a row at all.
#[tokio::test]
async fn compile_one_context_document_carries_the_body_verbatim() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    let body = "# Glossary\n\n**GMV** is gross merchandise value.\n";
    write(root, "docs/glossary.md", body);
    write(root, "README.md", "# nobody's context reaches this\n");
    write(
        root,
        "analyst.agentic.yml",
        "name: analyst\ncontext:\n  - ./docs/*.md\n",
    );

    let documents: Vec<_> = discover(root)
        .unwrap()
        .into_iter()
        .filter(|f| matches!(f.kind, FileKind::ContextDocument))
        .collect();
    assert_eq!(documents.len(), 1, "the README is not a context document");

    let rows = compile_one(&documents[0]).await.unwrap();
    match &rows[0] {
        CompiledRow::ContextDocument(d) => {
            assert_eq!(d.file_path, "docs/glossary.md");
            assert_eq!(d.content, body);
            assert_eq!(
                d.content_sha256,
                hex::encode(Sha256::digest(body.as_bytes()))
            );
            assert_eq!(
                row_dedupe_key(&rows[0], &documents[0].kind).as_deref(),
                Some("doc:docs/glossary.md")
            );
        }
        other => panic!("expected ContextDocument, got {:?}", other),
    }
}

/// Postgres `TEXT` cannot hold a NUL, and any file failure fails the whole
/// revision. So a NUL is dropped rather than refused: one odd `.md` under
/// a broad glob must not stop every promotion of the workspace.
#[tokio::test]
async fn a_nul_byte_in_a_context_document_is_dropped_not_a_failed_revision() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    write(root, "docs/odd.md", "looks like text\0and mostly is");
    write(
        root,
        "analyst.agentic.yml",
        "name: analyst\ncontext:\n  - ./docs/*.md\n",
    );

    let file = discover(root)
        .unwrap()
        .into_iter()
        .find(|f| matches!(f.kind, FileKind::ContextDocument))
        .expect("the document is discovered");
    let rows = compile_one(&file)
        .await
        .expect("a NUL does not fail the file");
    match &rows[0] {
        CompiledRow::ContextDocument(d) => {
            assert_eq!(d.content, "looks like textand mostly is");
            assert_eq!(
                d.content_sha256,
                hex::encode(Sha256::digest(d.content.as_bytes())),
                "the hash is of what is stored"
            );
        }
        other => panic!("expected ContextDocument, got {:?}", other),
    }
}

#[test]
fn derive_name_from_path_strips_known_suffixes() {
    assert_eq!(
        derive_name_from_path("agents/foo.agentic.yml"),
        "agents/foo"
    );
    assert_eq!(derive_name_from_path("views/v.view.yml"), "views/v");
    assert_eq!(derive_name_from_path("topics/t.topic.yml"), "topics/t");
    assert_eq!(derive_name_from_path("p/x.procedure.yml"), "p/x");
    assert_eq!(derive_name_from_path("p/z.automation.yml"), "p/z");
    assert_eq!(derive_name_from_path("pipe/a.airway.yml"), "pipe/a");
    assert_eq!(derive_name_from_path("noext"), "noext");
}
