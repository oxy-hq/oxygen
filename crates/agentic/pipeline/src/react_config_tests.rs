//! What a react build does with each `.agentic.yml` key: the keys it
//! ignores (listed, logged, and the agent still served), the ones it honors,
//! and the freshness hint. No model is called.

use std::collections::HashMap;
use std::sync::Arc;

use agentic_analytics::config::{AgentConfig, AgentRuntime, BuildContext};
use agentic_connector::{
    ConnectorError, DatabaseConnector, ExecutionResult, ResultSummary, SqlDialect,
};
use agentic_core::result::{CellValue, QueryResult, QueryRow};

use crate::react_config::{IgnoredKey, ignored_keys};
use crate::react_run::build_react_run;
use crate::react_run::load_catalog;
use crate::react_run::tests::{Five, NoBackstop, NoPlatform};

/// The keys a react run of `yaml` ignores, outside a preview, in a directory
/// with no files.
fn ignored(yaml: &str) -> Vec<String> {
    let config = AgentConfig::from_yaml(yaml).unwrap();
    let dir = tempfile::tempdir().unwrap();
    keys(&ignored_keys(
        &config,
        &BuildContext::default(),
        dir.path(),
        false,
    ))
}

fn keys(ignored: &[IgnoredKey]) -> Vec<String> {
    ignored.iter().map(|k| k.key.clone()).collect()
}

/// A context with one database react can serve.
fn one_database() -> BuildContext {
    BuildContext {
        extra_connectors: HashMap::from([(
            "wh".to_string(),
            Arc::new(Five) as Arc<dyn DatabaseConnector>,
        )]),
        ..BuildContext::default()
    }
}

/// `yaml` built as a react run over [`one_database`] in `dir`: it must
/// build, ignored keys or not.
async fn built(yaml: &str, dir: &std::path::Path) -> crate::react_run::ReactRun {
    let config = AgentConfig::from_yaml(yaml).unwrap();
    match build_react_run(&NoPlatform, &config, one_database(), dir).await {
        Ok(run) => run,
        Err(e) => panic!("the build must serve {yaml:?}: {e}"),
    }
}

/// A vendor engine is ignored, not refused: the build serves the agent on
/// react (nothing in it reads the engine, which is never pinged), with the
/// key listed and its reason.
#[tokio::test]
async fn build_ignores_semantic_engine() {
    let dir = tempfile::tempdir().unwrap();
    let run = built(
        "semantic_engine:\n  vendor: cube\n  base_url: http://x\n",
        dir.path(),
    )
    .await;
    assert_eq!(keys(&run.ignored), ["semantic_engine"]);
    assert!(
        run.ignored[0].reason.contains("airlayer"),
        "{:?}",
        run.ignored
    );
}

/// With a vendor engine and `semantic_only`, react has no views to query, so
/// the build still refuses, as for any `semantic_only` agent with no views;
/// the refusal is `react_refusal`'s.
#[tokio::test]
async fn semantic_engine_with_semantic_only_and_no_views_still_refuses() {
    let dir = tempfile::tempdir().unwrap();
    let yaml = "runtime: react\nsemantic_only: true\nsemantic_engine:\n  vendor: cube\n  \
                base_url: http://x\n";
    let config = AgentConfig::from_yaml(yaml).unwrap();
    let Err(err) = build_react_run(&NoPlatform, &config, one_database(), dir.path()).await else {
        panic!("semantic_only with no views must refuse");
    };
    assert!(
        err.starts_with("semantic_only: true needs a semantic model"),
        "{err}"
    );
}

/// Every agent runs on react, so a `runtime: fsm` left in a file is ignored
/// and listed; `runtime: react` asks for what happens anyway.
#[test]
fn runtime_fsm_is_ignored_with_a_warning() {
    assert_eq!(ignored("runtime: fsm\n"), ["runtime"]);
    assert!(ignored("runtime: react\n").is_empty());
}

#[tokio::test]
async fn build_ignores_validation() {
    assert_eq!(ignored("validation: {}\n"), ["validation"]);
    let dir = tempfile::tempdir().unwrap();
    let run = built("validation: {}\n", dir.path()).await;
    assert_eq!(keys(&run.ignored), ["validation"]);
}

/// A state's `instructions` are ignored, and really so: they never reach
/// the react prompt, which takes the top-level `instructions` alone.
#[tokio::test]
async fn build_ignores_state_instructions_and_keeps_them_out_of_the_prompt() {
    let yaml = "instructions: top-level rule\nstates:\n  solving:\n    \
                instructions: per-state secret rule\n";
    assert_eq!(ignored(yaml), ["states.solving.instructions"]);
    let dir = tempfile::tempdir().unwrap();
    let run = built(yaml, dir.path()).await;
    assert_eq!(keys(&run.ignored), ["states.solving.instructions"]);
    assert!(run.system.contains("top-level rule"), "{}", run.system);
    assert!(
        !run.system.contains("per-state secret rule"),
        "{}",
        run.system
    );
}

/// No state's `max_retries` reaches react (its loop has its own budgets),
/// `solving`'s included.
#[test]
fn build_ignores_state_max_retries() {
    for state in ["solving", "clarifying"] {
        let found = ignored(&format!("states:\n  {state}:\n    max_retries: 3\n"));
        assert_eq!(found, [format!("states.{state}.max_retries")]);
    }
}

/// The react loop is the `solving` client alone, so another state's
/// `model` or `thinking` is ignored, naming the key.
#[test]
fn build_ignores_model_and_thinking_on_a_state_other_than_solving() {
    assert_eq!(
        ignored("states:\n  clarifying:\n    model: cheap\n"),
        ["states.clarifying.model"]
    );
    assert_eq!(
        ignored("states:\n  interpreting:\n    thinking: disabled\n"),
        ["states.interpreting.thinking"]
    );
    // Sorted state names, then the key order: the same list every time.
    let found = ignored(
        "states:\n  solving:\n    max_retries: 2\n  clarifying:\n    thinking: disabled\n    \
         model: cheap\n",
    );
    assert_eq!(
        found,
        [
            "states.clarifying.thinking",
            "states.clarifying.model",
            "states.solving.max_retries",
        ]
    );
}

/// Every ignored key in one agent: the build serves it on react with all of
/// them listed, and the served metadata patch carries each with its reason.
#[tokio::test]
async fn an_agent_with_every_ignored_key_is_served_with_them_listed() {
    let yaml = "validation: {}\nsemantic_engine:\n  vendor: cube\n  base_url: http://x\n\
                llm:\n  vendor: openai\n  model: m\n  max_tokens: 900\n  advisor:\n    \
                model: a\nstates:\n  solving:\n    instructions: x\n";
    let dir = tempfile::tempdir().unwrap();
    let run = built(yaml, dir.path()).await;
    let expected = [
        "semantic_engine",
        "validation",
        "llm.max_tokens",
        "llm.advisor",
        "states.solving.instructions",
    ];
    assert_eq!(keys(&run.ignored), expected);
    let patch = crate::react_config::ignored_patch(&run.ignored).unwrap();
    let listed = patch["ignored_keys"].as_array().unwrap();
    let listed: Vec<&str> = listed.iter().map(|k| k["key"].as_str().unwrap()).collect();
    assert_eq!(listed, expected);
    assert!(patch["ignored_keys"][0]["reason"].is_string(), "{patch}");
    assert_eq!(crate::react_config::ignored_patch(&[]), None);
}

#[test]
fn build_allows_state_model() {
    let yaml = "states:\n  solving:\n    model: some-model\n    thinking: disabled\n";
    assert!(ignored(yaml).is_empty());
}

/// A connector that answers the freshness probe with one date.
struct Probed;

#[async_trait::async_trait]
impl DatabaseConnector for Probed {
    fn dialect(&self) -> SqlDialect {
        SqlDialect::Postgres
    }

    async fn execute_query(&self, _: &str, _: u64) -> Result<ExecutionResult, ConnectorError> {
        Ok(ExecutionResult {
            result: QueryResult {
                columns: vec!["max".into()],
                rows: vec![QueryRow(vec![CellValue::Text("2026-03-02".into())])],
                total_row_count: 1,
                truncated: false,
            },
            summary: ResultSummary {
                row_count: 1,
                columns: Vec::new(),
            },
        })
    }
}

#[tokio::test]
async fn freshness_hint_follows_the_date_hint() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("sales.view.yml"),
        "name: sales\ntable: sales\ndatasource: warehouse\n\
         meta:\n  freshness_watermark_column: [\"day\"]\n  freshness_expected_cadence: [\"daily\"]\n\
         dimensions:\n  - name: day\n    type: date\n    expr: day\n\
         measures:\n  - name: n\n    type: count\n",
    )
    .unwrap();
    let config = AgentConfig::from_yaml("runtime: react\ncontext:\n  - ./*.view.yml\n").unwrap();
    let ctx = BuildContext {
        extra_connectors: HashMap::from([(
            "warehouse".to_string(),
            Arc::new(Probed) as Arc<dyn DatabaseConnector>,
        )]),
        ..BuildContext::default()
    };
    let catalog = load_catalog(&config, &ctx, dir.path()).unwrap();
    let hint = crate::react_config::dynamic_hint(
        "Today is 2026-03-10.".into(),
        "freshness-test",
        catalog.as_deref(),
        &ctx.extra_connectors,
        "warehouse",
    )
    .await;
    assert_eq!(
        hint,
        "Today is 2026-03-10.\nData coverage: sales through 2026-03-02 (daily)."
    );
    // No catalog, no coverage line: the date hint alone.
    let bare = crate::react_config::dynamic_hint(
        "Today is 2026-03-10.".into(),
        "freshness-test",
        None,
        &ctx.extra_connectors,
        "warehouse",
    )
    .await;
    assert_eq!(bare, "Today is 2026-03-10.");
}

/// Every BIRD react config parses and sets no key react ignores; the
/// connectors the build also needs are the harness's, not this test's.
#[test]
fn bird_react_agents_build() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../evals/bird");
    let mut seen = 0;
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if !name.ends_with(".react.agentic.yml") {
            continue;
        }
        let yaml = std::fs::read_to_string(&path).unwrap();
        let config = AgentConfig::from_yaml(&yaml).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(config.runtime, Some(AgentRuntime::React), "{name}");
        let found = ignored_keys(&config, &BuildContext::default(), &dir, false);
        assert!(found.is_empty(), "{name}: {found:?}");
        seen += 1;
    }
    assert!(seen >= 4, "found {seen} BIRD react configs");
}

/// On a provider that applies no output cap, `llm.max_tokens` is ignored:
/// listed, and the engine is given none.
#[test]
fn build_ignores_max_tokens_on_a_provider_that_has_no_cap() {
    for vendor in ["openai", "openai_compat"] {
        let yaml = format!("llm:\n  vendor: {vendor}\n  model: m\n  max_tokens: 900\n");
        assert_eq!(ignored(&yaml), ["llm.max_tokens"], "{vendor}");
        let config = AgentConfig::from_yaml(&yaml).unwrap();
        let ctx = BuildContext::default();
        let cfg = crate::react_config::engine_config(&config, &ctx, "Today is x.".into());
        assert_eq!(cfg.max_tokens, None, "{vendor}");
    }
}

#[test]
fn build_honors_max_tokens_on_anthropic() {
    let yaml = "runtime: react\nllm:\n  vendor: anthropic\n  model: m\n  max_tokens: 900\n";
    let config = AgentConfig::from_yaml(yaml).unwrap();
    let ctx = BuildContext::default();
    assert!(ignored("llm:\n  vendor: anthropic\n  model: m\n  max_tokens: 900\n").is_empty());
    let cfg = crate::react_config::engine_config(&config, &ctx, "Today is x.".into());
    assert_eq!(cfg.max_tokens, Some(900));
}

/// On a provider with no advisor, `llm.advisor` is ignored, and really so:
/// the prompt never tells the model to call it and no nudge points at it.
#[tokio::test]
async fn build_ignores_an_advisor_on_a_provider_that_has_none() {
    for vendor in ["openai", "openai_compat"] {
        let yaml = format!("llm:\n  vendor: {vendor}\n  model: m\n  advisor:\n    model: a\n");
        assert_eq!(ignored(&yaml), ["llm.advisor"], "{vendor}");
        let dir = tempfile::tempdir().unwrap();
        let run = built(&yaml, dir.path()).await;
        assert!(
            !run.system.contains("Call the advisor"),
            "{vendor}: {}",
            run.system
        );
        assert!(run.analytics.nudge.is_none(), "{vendor}");
    }
}

/// On Anthropic the advisor is honored, with the documented defaults filled
/// in; an unknown key under it is a parse error.
#[test]
fn build_honors_an_advisor_on_anthropic_with_defaults() {
    let yaml = "runtime: react\nllm:\n  vendor: anthropic\n  model: claude-sonnet-5-5\n  advisor:\n    model: claude-opus-5-5\n";
    let config = AgentConfig::from_yaml(yaml).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let ctx = BuildContext::default();
    assert!(ignored_keys(&config, &ctx, dir.path(), false).is_empty());
    let advisor = config.llm.advisor.as_ref().unwrap().to_config();
    assert_eq!(advisor.model, "claude-opus-5-5");
    assert_eq!(
        (advisor.max_uses, advisor.max_tokens),
        (Some(3), Some(2048))
    );
    let typo = "runtime: react\nllm:\n  advisor:\n    model: x\n    max_use: 2\n";
    assert!(AgentConfig::from_yaml(typo).is_err());
}

/// An agent whose databases include one with no database-level read-only
/// path gets no react run: its queries would rest on the gate alone.
#[tokio::test]
async fn build_refuses_a_database_without_read_only() {
    let dir = tempfile::tempdir().unwrap();
    let config = AgentConfig::from_yaml("runtime: react\n").unwrap();
    let ctx = BuildContext {
        extra_connectors: HashMap::from([
            (
                "wh".to_string(),
                Arc::new(Five) as Arc<dyn DatabaseConnector>,
            ),
            (
                "bq".to_string(),
                Arc::new(NoBackstop) as Arc<dyn DatabaseConnector>,
            ),
            (
                "aa_bq".to_string(),
                Arc::new(NoBackstop) as Arc<dyn DatabaseConnector>,
            ),
        ]),
        ..BuildContext::default()
    };
    let Err(err) = build_react_run(&NoPlatform, &config, ctx, dir.path()).await else {
        panic!("the build must refuse");
    };
    assert_eq!(
        err,
        "This agent uses aa_bq (BigQuery). Oxygen can only answer questions over a database it \
         can open read-only, and BigQuery isn't supported yet."
    );
}

/// A read-only path whose connection refuses every query, as a Postgres
/// superuser login does.
pub(crate) struct NotReady;

#[async_trait::async_trait]
impl DatabaseConnector for NotReady {
    fn dialect(&self) -> SqlDialect {
        SqlDialect::Postgres
    }

    async fn execute_query(&self, _: &str, _: u64) -> Result<ExecutionResult, ConnectorError> {
        Ok(ExecutionResult::empty())
    }

    fn supports_read_only(&self) -> bool {
        true
    }

    async fn read_only_ready(&self) -> Result<(), ConnectorError> {
        Err(ConnectorError::Other(
            "connect as a least-privilege role".into(),
        ))
    }
}

/// A database whose read-only path would refuse every query refuses the
/// run at its build, naming the database and the reason.
#[tokio::test]
async fn build_refuses_a_database_whose_read_only_path_is_not_ready() {
    let dir = tempfile::tempdir().unwrap();
    let config = AgentConfig::from_yaml("runtime: react\n").unwrap();
    let ctx = BuildContext {
        extra_connectors: HashMap::from([
            (
                "wh".to_string(),
                Arc::new(Five) as Arc<dyn DatabaseConnector>,
            ),
            (
                "pg".to_string(),
                Arc::new(NotReady) as Arc<dyn DatabaseConnector>,
            ),
        ]),
        ..BuildContext::default()
    };
    let Err(err) = build_react_run(&NoPlatform, &config, ctx, dir.path()).await else {
        panic!("the build must refuse");
    };
    assert_eq!(
        err,
        "Oxygen couldn't confirm that pg is read-only: connect as a least-privilege role"
    );
}

/// `semantic_only` with no semantic model refuses the run at its build,
/// before any model call: the agent could answer nothing.
#[tokio::test]
async fn build_refuses_semantic_only_without_a_semantic_model() {
    let dir = tempfile::tempdir().unwrap();
    let config = AgentConfig::from_yaml("runtime: react\nsemantic_only: true\n").unwrap();
    assert!(config.semantic_only);
    let ctx = BuildContext {
        extra_connectors: HashMap::from([(
            "wh".to_string(),
            Arc::new(Five) as Arc<dyn DatabaseConnector>,
        )]),
        ..BuildContext::default()
    };
    let Err(err) = build_react_run(&NoPlatform, &config, ctx, dir.path()).await else {
        panic!("the build must refuse");
    };
    assert!(
        err.starts_with("semantic_only: true needs a semantic model"),
        "{err}"
    );
}

const DEMO_FSM: &str = include_str!("../../../../examples/analytics.agentic.yml");
const DEMO_REACT: &str = include_str!("../../../../examples/analytics.react.agentic.yml");

/// The Demo workspace's react eval twin (the parity cases'
/// `examples/testing/parity.react.test.yml` target) sets no key react
/// ignores, and its `context:` globs, resolved in `examples/`, reach no
/// automation file, so a parity run compares the runtimes on equal configs.
#[test]
fn the_demo_react_twin_is_accepted() {
    let config = AgentConfig::from_yaml(DEMO_REACT).unwrap();
    assert_eq!(config.runtime, Some(AgentRuntime::React));
    let ctx = BuildContext::default();
    let examples = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../examples");
    // The check passes a context that does not resolve, so prove this one does.
    let resolved = config.resolve_context(&examples).unwrap();
    assert!(!resolved.semantic_files.is_empty(), "examples/ not found");
    let found = ignored_keys(&config, &ctx, &examples, false);
    assert!(found.is_empty(), "{found:?}");
}

/// The twin is the FSM agent minus its `states:` block (react ignores those
/// keys) and its automation glob (react cannot run an automation as an
/// answer), with `runtime: react` for the FSM agent's `runtime: fsm` (the
/// harness runs an agent with no key on react, so the oracle says so), each
/// below a header comment. Any other drift would make a parity difference the
/// config's, not the runtime's.
#[test]
fn the_demo_react_twin_differs_from_the_fsm_agent_only_by_runtime() {
    let mut in_states = false;
    let fsm: Vec<&str> = DEMO_FSM
        .lines()
        .skip_while(|l| l.starts_with('#'))
        .collect();
    assert_eq!(fsm.iter().filter(|l| **l == "runtime: fsm").count(), 1);
    let fsm: Vec<&str> = fsm
        .into_iter()
        .filter(|l| *l != "runtime: fsm")
        .filter(|l| {
            if l.starts_with("states:") {
                in_states = true;
            } else if !l.starts_with(' ') {
                in_states = false;
            }
            !in_states && !l.trim_end().ends_with(".automation.yml")
        })
        .collect();
    let react: Vec<&str> = DEMO_REACT
        .lines()
        .skip_while(|l| l.starts_with('#'))
        .collect();
    assert_eq!(react.iter().filter(|l| **l == "runtime: react").count(), 1);
    let react: Vec<&str> = react
        .into_iter()
        .filter(|l| *l != "runtime: react")
        .collect();
    assert_eq!(react, fsm);
    assert!(!fsm.iter().any(|l| l.starts_with("runtime:")));
}

/// The automation entry [`ignored_keys`] lists for `context` resolved in a
/// directory holding `files`, outside a workspace preview unless `preview`:
/// its reason, or `None` when it lists none.
fn automations(files: &[&str], context: &[&str], preview: bool) -> Option<String> {
    let dir = tempfile::tempdir().unwrap();
    for name in files {
        let body = match name.ends_with(".sql") {
            true => "/*\n  oxy:\n    description: count stores\n*/\nSELECT 1\n",
            false => "name: x\ntasks: []\n",
        };
        std::fs::write(dir.path().join(name), body).unwrap();
    }
    let globs: String = context.iter().map(|g| format!("  - {g}\n")).collect();
    let context = match globs.is_empty() {
        true => String::new(),
        false => format!("context:\n{globs}"),
    };
    let config = AgentConfig::from_yaml(&format!("runtime: react\n{context}")).unwrap();
    let found = ignored_keys(&config, &BuildContext::default(), dir.path(), preview);
    found
        .into_iter()
        .find(|k| k.key == "context (automations)")
        .map(|k| k.reason)
}

/// An automation the FSM could answer with is ignored, naming the file and
/// why, whichever accepted extension it has.
#[test]
fn build_ignores_automation_files_in_context() {
    for name in [
        "weekly.automation.yml",
        "weekly.automation.yaml",
        "weekly.procedure.yml",
        "weekly.procedure.yaml",
    ] {
        let msg = automations(&[name], &["./*"], false).expect(name);
        assert!(
            msg.contains("cannot run an automation as an answer"),
            "{msg}"
        );
        assert!(msg.contains(name), "{msg}");
    }
    let msg = automations(&["a.automation.yml", "b.procedure.yml"], &["./*"], false).unwrap();
    assert!(msg.contains("and 1 more"), "{msg}");
}

/// An agent whose context reaches an automation is served on react, and its
/// file tools never offer the automation (`react::files`).
#[tokio::test]
async fn an_agent_with_automations_in_its_context_is_served_without_them() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("weekly.automation.yml"),
        "name: x\ntasks: []\n",
    )
    .unwrap();
    std::fs::write(dir.path().join("notes.md"), "store notes\n").unwrap();
    let run = built("context:\n  - ./*\n", dir.path()).await;
    assert_eq!(keys(&run.ignored), ["context (automations)"]);
    assert!(run.system.contains("notes.md"), "{}", run.system);
    assert!(
        !run.system.contains("weekly.automation.yml"),
        "{}",
        run.system
    );
}

/// Verified `.sql` files are the FSM's automation list too, but react runs
/// them (`react::verified`), so they are not listed; nor is a plain `.sql`
/// example, or a context that reaches no automation at all (an automation
/// beside it that no glob names included).
#[test]
fn build_allows_a_context_without_automation_files() {
    let files = ["count.sql", "weekly.automation.yml"];
    assert_eq!(automations(&files, &["./*.sql"], false), None);
    let files = ["orders.view.yml", "notes.md", "weekly.automation.yml"];
    assert_eq!(
        automations(&files, &["./*.view.yml", "./*.md"], false),
        None
    );
    assert_eq!(automations(&[], &[], false), None);
}

/// In a workspace preview the FSM has no automation runner either
/// (`platform::preview::automation_subrun_runner`), so react loses nothing
/// and lists nothing.
#[test]
fn build_allows_automation_files_in_a_workspace_preview() {
    let files = ["weekly.automation.yml"];
    assert_eq!(automations(&files, &["./*"], true), None);
}
