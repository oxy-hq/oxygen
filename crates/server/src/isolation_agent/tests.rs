//! The model proxy against a provider double, and the executor against an
//! isolation double that records what it was asked and told.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agentic_core::airconductor::ExecutingTask;
use agentic_core::delegation::{NO_CLAIM, TaskAssignment, TaskOutcome, TaskSpec};
use agentic_core::llm::{
    LlmCallGate, LlmCallSource, LlmCallUsage, LlmCaller, LlmRecordError, LlmRefusal,
};
use agentic_core::task_executor::TaskExecutor;
use async_trait::async_trait;
use axum::Router;
use axum::body::Body;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::response::IntoResponse;
use axum::routing::post;
use chrono::{DateTime, Utc};
use oxy_api_admin::isolation_agent::{ISOLATION_AGENT_KIND, IsolationAgentTask};
use oxy_isolation::{
    AcquireRequest, BackendInfo, Capabilities, Command, ExitStatus, Grant, IsolatedEnv,
    IsolatedProcess, Isolation, IsolationError, Kill, Level, Network, PlatformEndpoint,
};
use oxy_shared::feature_flags::{FeatureFlags, FlagScope};
use serde_json::{Value, json};
use uuid::Uuid;

use super::credential::{ApiKey, CredentialError, ModelCredentials};
use super::executor::IsolationAgentExecutor;
use super::proxy::{self, ProxyState};
use super::service::{ModelProxy, ProxySource};
use crate::isolation_reports::RecordedReports;
use crate::isolation_run_tokens::{
    self, RunScope, RunTally, RunTokenStore, StoredToken, TokenError,
};

const KEY: &str = "sk-ant-the-workspace-key";

// ── doubles ────────────────────────────────────────────────────────────────

#[derive(Default)]
struct FakeGate {
    refuse: AtomicBool,
    admitted: AtomicUsize,
    recorded: Mutex<Vec<(LlmCaller, LlmCallUsage)>>,
}

#[async_trait]
impl LlmCallGate for FakeGate {
    async fn admit(&self, _: &LlmCaller) -> Result<(), LlmRefusal> {
        self.admitted.fetch_add(1, Ordering::SeqCst);
        if self.refuse.load(Ordering::SeqCst) {
            Err(LlmRefusal::Suspended)
        } else {
            Ok(())
        }
    }
    async fn record(&self, c: &LlmCaller, u: &LlmCallUsage) -> Result<(), LlmRecordError> {
        self.recorded.lock().unwrap().push((c.clone(), u.clone()));
        Ok(())
    }
}

/// The shared token store, in memory: what two workers' proxies both read.
/// Holds only hashes, as the real one does.
#[derive(Default)]
struct MemoryTokens {
    down: AtomicBool,
    rows: Mutex<HashMap<[u8; 32], (StoredToken, RunTally)>>,
}

impl MemoryTokens {
    /// `run` minted a token, and every one it minted is revoked.
    fn all_revoked(&self, run: &str) -> bool {
        let rows = self.rows.lock().unwrap();
        let mine: Vec<_> = rows
            .values()
            .filter(|(r, _)| r.scope.run_id == run)
            .collect();
        !mine.is_empty() && mine.iter().all(|(r, _)| r.revoked_at.is_some())
    }
}

#[async_trait]
impl RunTokenStore for MemoryTokens {
    async fn insert(
        &self,
        hash: [u8; 32],
        scope: &RunScope,
        expires_at: DateTime<Utc>,
    ) -> Result<(), String> {
        let row = StoredToken {
            hash,
            scope: scope.clone(),
            expires_at,
            revoked_at: None,
        };
        self.rows
            .lock()
            .unwrap()
            .insert(hash, (row, RunTally::default()));
        Ok(())
    }
    async fn fetch(&self, hash: &[u8; 32]) -> Result<Option<StoredToken>, String> {
        if self.down.load(Ordering::SeqCst) {
            return Err("the store is down".into());
        }
        Ok(self.rows.lock().unwrap().get(hash).map(|(r, _)| r.clone()))
    }
    async fn revoke_run(&self, run_id: &str, now: DateTime<Utc>) -> Result<(), String> {
        for (row, _) in self.rows.lock().unwrap().values_mut() {
            if row.scope.run_id == run_id && row.revoked_at.is_none() {
                row.revoked_at = Some(now);
            }
        }
        Ok(())
    }
    async fn add_usage(&self, hash: &[u8; 32], u: &LlmCallUsage) -> Result<(), String> {
        let mut rows = self.rows.lock().unwrap();
        let (_, t) = rows.get_mut(hash).ok_or("no such token")?;
        t.calls += 1;
        t.failed += u64::from(u.failed);
        t.input += u.input_tokens;
        t.output += u.output_tokens;
        t.cache_read += u.cache_read_tokens;
        t.cache_write += u.cache_write_tokens;
        Ok(())
    }
    async fn tally(&self, run_id: &str) -> Result<RunTally, String> {
        let rows = self.rows.lock().unwrap();
        let mut sum = RunTally::default();
        for (_, t) in rows.values().filter(|(r, _)| r.scope.run_id == run_id) {
            sum.calls += t.calls;
            sum.input += t.input;
            sum.output += t.output;
        }
        Ok(sum)
    }
}

fn scope(run: &str) -> RunScope {
    RunScope {
        run_id: run.into(),
        org_id: Uuid::from_u128(7),
        workspace_id: Uuid::from_u128(8),
    }
}

async fn mint(store: &MemoryTokens, run: &str, ttl: chrono::Duration) -> String {
    isolation_run_tokens::mint(store, &scope(run), ttl, Utc::now())
        .await
        .unwrap()
}

#[derive(Default)]
struct Upstream {
    seen: Mutex<Vec<HeaderMap>>,
}

const STREAM: &str = "event: message_start\n\
data: {\"type\":\"message_start\",\"message\":{\"model\":\"claude-x\",\"usage\":{\"input_tokens\":9,\"output_tokens\":1}}}\n\n\
event: message_delta\n\
data: {\"type\":\"message_delta\",\"usage\":{\"output_tokens\":5}}\n\n";

async fn upstream_messages(
    State(up): State<Arc<Upstream>>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> axum::response::Response {
    up.seen.lock().unwrap().push(headers);
    let req: Value = serde_json::from_slice(&body).unwrap();
    if req["stream"] == json!(true) {
        return ([("content-type", "text/event-stream")], Body::from(STREAM)).into_response();
    }
    axum::Json(json!({
        "model": "claude-x", "content": [{"type": "text", "text": "hi"}],
        "usage": {"input_tokens": 10, "output_tokens": 7, "cache_read_input_tokens": 2}
    }))
    .into_response()
}

/// Two workers' proxies over one store, each with its own gate (as each
/// worker has its own pool), and one live token for `run-1`.
struct Rig {
    base: String,
    /// The second worker.
    base_b: String,
    store: Arc<MemoryTokens>,
    gate: Arc<FakeGate>,
    gate_b: Arc<FakeGate>,
    upstream: Arc<Upstream>,
    token: String,
}

async fn serve(router: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    format!("http://{addr}")
}

async fn worker(store: &Arc<MemoryTokens>, gate: &Arc<FakeGate>, upstream: String) -> String {
    serve(proxy::router(ProxyState::new(
        store.clone(),
        Arc::new(Creds(true)),
        gate.clone(),
        reqwest::Client::new(),
        upstream,
    )))
    .await
}

async fn rig() -> Rig {
    let upstream = Arc::new(Upstream::default());
    let up_base = serve(
        Router::new()
            .route("/v1/messages", post(upstream_messages))
            .with_state(upstream.clone()),
    )
    .await;
    let store = Arc::new(MemoryTokens::default());
    let (gate, gate_b) = (Arc::new(FakeGate::default()), Arc::new(FakeGate::default()));
    let token = mint(&store, "run-1", chrono::Duration::seconds(60)).await;
    let base = worker(&store, &gate, up_base.clone()).await;
    let base_b = worker(&store, &gate_b, up_base).await;
    Rig {
        base,
        base_b,
        store,
        gate,
        gate_b,
        upstream,
        token,
    }
}

async fn post_messages(rig: &Rig, auth: Option<(&str, String)>, body: Value) -> reqwest::Response {
    let mut req = reqwest::Client::new()
        .post(format!("{}/v1/messages", rig.base))
        .json(&body);
    if let Some((name, value)) = auth {
        req = req.header(name, value);
    }
    req.send().await.unwrap()
}

#[path = "proxy_tests.rs"]
mod proxy_tests;

// ── the executor ───────────────────────────────────────────────────────────

struct Flags(bool);
impl FeatureFlags for Flags {
    fn enabled(&self, key: &'static str, _: FlagScope) -> bool {
        key == "isolation_agent" && self.0
    }
    fn rollout_on(&self, _: &'static str) -> bool {
        false
    }
}
static ON: Flags = Flags(true);
static OFF: Flags = Flags(false);

struct FixedProxy(Option<Arc<ModelProxy>>);
#[async_trait]
impl ProxySource for FixedProxy {
    async fn proxy(&self) -> Result<Arc<ModelProxy>, String> {
        self.0
            .clone()
            .ok_or_else(|| "the model proxy is not configured".to_string())
    }
}

struct Creds(bool);
#[async_trait]
impl ModelCredentials for Creds {
    async fn credential(&self, _: Uuid) -> Result<ApiKey, CredentialError> {
        if self.0 {
            Ok(ApiKey::new(KEY))
        } else {
            Err(CredentialError::Missing)
        }
    }
}

/// What the double saw.
#[derive(Default)]
struct Seen {
    acquires: Vec<AcquireRequest>,
    commands: Vec<Command>,
    stdin: Vec<u8>,
    live_at_exit: Option<bool>,
    released: bool,
}

struct FakeIsolation {
    seen: Arc<Mutex<Seen>>,
    tokens: Arc<MemoryTokens>,
    /// What acquire answers instead of an environment, when set.
    refuse: Option<IsolationError>,
    network: Network,
    exit: ExitStatus,
    stdout: Vec<u8>,
}

#[async_trait]
impl Isolation for FakeIsolation {
    fn backend(&self) -> BackendInfo {
        BackendInfo {
            name: "fake",
            level: Level::MicroVm,
            capabilities: Capabilities::NONE,
        }
    }
    async fn acquire(&self, r: AcquireRequest) -> Result<Box<dyn IsolatedEnv>, IsolationError> {
        self.seen.lock().unwrap().acquires.push(r.clone());
        if let Some(e) = &self.refuse {
            return Err(e.clone());
        }
        let grant = Grant {
            level: Level::MicroVm,
            network: self.network.clone(),
            network_enforced: true,
            resources: r.resources,
            resources_enforced: true,
            ttl: r.ttl,
            idle_timeout: None,
            capabilities: Capabilities::NONE,
            scratch_dir: Some("/scratch".into()),
        };
        Ok(Box::new(FakeEnv {
            grant,
            seen: self.seen.clone(),
            tokens: self.tokens.clone(),
            exit: self.exit,
            stdout: self.stdout.clone(),
        }))
    }
}

struct FakeEnv {
    grant: Grant,
    seen: Arc<Mutex<Seen>>,
    tokens: Arc<MemoryTokens>,
    exit: ExitStatus,
    stdout: Vec<u8>,
}

#[async_trait]
impl IsolatedEnv for FakeEnv {
    fn id(&self) -> &str {
        "env-1"
    }
    fn grant(&self) -> &Grant {
        &self.grant
    }
    async fn exec(&self, command: Command) -> Result<IsolatedProcess, IsolationError> {
        self.seen.lock().unwrap().commands.push(command);
        let (stdin_w, mut stdin_r) = tokio::io::duplex(1 << 20);
        let capture = tokio::spawn(async move {
            let mut got = Vec::new();
            tokio::io::AsyncReadExt::read_to_end(&mut stdin_r, &mut got)
                .await
                .unwrap();
            got
        });
        let (seen, tokens, exit) = (self.seen.clone(), self.tokens.clone(), self.exit);
        Ok(IsolatedProcess {
            stdin: Box::pin(stdin_w),
            stdout: Box::pin(std::io::Cursor::new(self.stdout.clone())),
            stderr: Box::pin(std::io::Cursor::new(b"boom".to_vec())),
            exit: Box::pin(async move {
                let got = capture.await.unwrap();
                let token = String::from_utf8_lossy(&got)
                    .lines()
                    .next()
                    .unwrap_or("")
                    .to_string();
                let live = isolation_run_tokens::verify(&*tokens, &token, Utc::now())
                    .await
                    .is_ok();
                let mut s = seen.lock().unwrap();
                s.live_at_exit = Some(live);
                s.stdin = got;
                Ok(exit)
            }),
            kill: Kill::new(|| {}),
        })
    }
    async fn release(self: Box<Self>) -> Result<(), IsolationError> {
        self.seen.lock().unwrap().released = true;
        Ok(())
    }
}

fn task() -> IsolationAgentTask {
    IsolationAgentTask {
        workspace_id: Uuid::from_u128(8),
        org_id: Uuid::from_u128(7),
        prompt: "say hi".into(),
        model: Some("claude-haiku-4-5".into()),
        timeout_secs: 60,
    }
}

struct Exec {
    outcome: TaskOutcome,
    seen: Arc<Mutex<Seen>>,
    tokens: Arc<MemoryTokens>,
    /// What the run recorded as a failed run's report.
    reports: Arc<RecordedReports>,
}

struct Setup {
    flags: &'static Flags,
    proxy: bool,
    creds: bool,
    refuse: Option<IsolationError>,
    network: Network,
    exit: ExitStatus,
    stdout: &'static str,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            flags: &ON,
            proxy: true,
            creds: true,
            refuse: None,
            network: Network::Platform(vec![PlatformEndpoint::ModelProxy]),
            exit: ExitStatus::Exited(0),
            stdout: r#"{"type":"result","result":"hi there"}"#,
        }
    }
}

async fn run(s: Setup) -> Exec {
    let tokens = Arc::new(MemoryTokens::default());
    let seen = Arc::new(Mutex::new(Seen::default()));
    let reports = Arc::new(RecordedReports::default());
    let proxy = ModelProxy {
        tokens: tokens.clone(),
        base_url: "http://10.0.0.5:8089".into(),
    };
    let executor = IsolationAgentExecutor {
        isolation: Arc::new(FakeIsolation {
            seen: seen.clone(),
            tokens: tokens.clone(),
            refuse: s.refuse,
            network: s.network,
            exit: s.exit,
            stdout: s.stdout.as_bytes().to_vec(),
        }),
        flags: s.flags,
        proxy: Arc::new(FixedProxy(s.proxy.then(|| Arc::new(proxy)))),
        credentials: Arc::new(Creds(s.creds)),
        reports: reports.clone(),
    };
    let assignment = TaskAssignment {
        task_id: "run-1".into(),
        parent_task_id: None,
        run_id: "run-1".into(),
        spec: TaskSpec::Custom {
            kind: ISOLATION_AGENT_KIND.into(),
            payload: serde_json::to_value(task()).unwrap(),
        },
        policy: None,
        claim_epoch: NO_CLAIM,
    };
    let ExecutingTask { mut outcomes, .. } = executor.execute(assignment).await.expect("accepted");
    let outcome = outcomes.recv().await.expect("one terminal outcome");
    Exec {
        outcome,
        seen,
        tokens,
        reports,
    }
}

/// The one report a failed run kept, for `run-1`.
fn kept_report(e: &Exec) -> Value {
    let mut kept = e.reports.taken();
    assert_eq!(kept.len(), 1, "one report: {kept:?}");
    let (run, report) = kept.remove(0);
    assert_eq!(run, "run-1");
    report
}

fn failed(o: TaskOutcome) -> String {
    match o {
        TaskOutcome::Failed(why) => why,
        other => panic!("expected Failed, got {other:?}"),
    }
}

#[tokio::test]
async fn the_cli_gets_the_token_on_stdin_only_and_the_proxy_as_its_one_way_out() {
    let e = run(Setup::default()).await;
    assert!(
        e.reports.taken().is_empty(),
        "a done run carries its own report"
    );
    let TaskOutcome::Done { answer, metadata } = e.outcome else {
        panic!("{:?}", e.outcome)
    };
    assert_eq!(answer, "hi there");
    assert_eq!(
        metadata.unwrap()["exit"],
        json!({"kind": "exited", "code": 0})
    );

    let stdin = {
        let s = e.seen.lock().unwrap();
        let req = &s.acquires[0];
        assert_eq!(
            req.network,
            Network::Platform(vec![PlatformEndpoint::ModelProxy])
        );
        assert_eq!(req.min_level, Level::MicroVm);
        assert!(req.ttl <= Duration::from_secs(15 * 60));

        let stdin = String::from_utf8(s.stdin.clone()).unwrap();
        let (token, prompt) = stdin.split_once('\n').unwrap();
        assert!(token.starts_with("oxrun_") && prompt == "say hi");

        // Neither the token nor the key is in argv or in the environment.
        let cmd = &s.commands[0];
        let shown = format!("{:?}", cmd);
        assert!(!shown.contains(token) && !shown.contains(KEY), "{shown}");
        assert!(
            cmd.env
                .contains(&("ANTHROPIC_BASE_URL".into(), "http://10.0.0.5:8089".into()))
        );
        assert_eq!(cmd.argv[0], "bash");

        // Live while the CLI ran, revoked once the run ended.
        assert_eq!(s.live_at_exit, Some(true));
        assert!(s.released);
        stdin
    };
    let (token, _) = stdin.split_once('\n').unwrap();
    assert_eq!(
        isolation_run_tokens::verify(&*e.tokens, token, Utc::now())
            .await
            .unwrap_err(),
        TokenError::Revoked
    );
}

#[tokio::test]
async fn a_flag_that_is_off_acquires_nothing() {
    let e = run(Setup {
        flags: &OFF,
        ..Setup::default()
    })
    .await;
    assert!(
        e.reports.taken().is_empty(),
        "no sandbox, nothing to report"
    );
    assert!(failed(e.outcome).contains("off for this org"));
    assert!(e.seen.lock().unwrap().acquires.is_empty());
}

#[tokio::test]
async fn no_proxy_or_no_model_key_acquires_nothing() {
    let e = run(Setup {
        proxy: false,
        ..Setup::default()
    })
    .await;
    assert!(failed(e.outcome).contains("not configured"));
    assert!(e.seen.lock().unwrap().acquires.is_empty());

    let e = run(Setup {
        creds: false,
        ..Setup::default()
    })
    .await;
    assert!(failed(e.outcome).contains("no model credential"));
    assert!(e.seen.lock().unwrap().acquires.is_empty());
}

#[tokio::test]
async fn a_grant_with_more_network_than_asked_ends_the_run_before_the_cli_starts() {
    let e = run(Setup {
        network: Network::PublicOnly,
        ..Setup::default()
    })
    .await;
    let report = kept_report(&e);
    assert_eq!(report["env_id"], "env-1");
    assert!(report["acquire_ms"].is_number(), "{report}");
    assert!(
        report["error"]
            .as_str()
            .unwrap()
            .contains("does not honour")
    );
    assert!(failed(e.outcome).contains("does not honour"));
    let s = e.seen.lock().unwrap();
    assert!(s.commands.is_empty(), "the CLI never started");
    assert!(s.released);
}

#[tokio::test]
async fn a_cli_that_fails_fails_the_run_and_still_releases_and_revokes() {
    let e = run(Setup {
        exit: ExitStatus::Exited(2),
        stdout: "",
        ..Setup::default()
    })
    .await;
    let report = kept_report(&e);
    assert_eq!(report["exit"], json!({ "kind": "exited", "code": 2 }));
    assert_eq!(report["env_id"], "env-1");
    assert!(report["acquire_ms"].is_number(), "{report}");
    assert!(report["stderr_tail"].as_str().unwrap().contains("boom"));
    let why = failed(e.outcome);
    assert!(
        why.contains("did not exit 0") && why.contains("boom"),
        "{why}"
    );
    let stdin = {
        let s = e.seen.lock().unwrap();
        assert!(s.released);
        String::from_utf8(s.stdin.clone()).unwrap()
    };
    assert_eq!(
        isolation_run_tokens::verify(&*e.tokens, stdin.lines().next().unwrap(), Utc::now())
            .await
            .unwrap_err(),
        TokenError::Revoked
    );
}

#[tokio::test]
async fn a_timed_out_cli_is_a_failure_not_an_answer() {
    let e = run(Setup {
        exit: ExitStatus::TimedOut,
        ..Setup::default()
    })
    .await;
    assert_eq!(kept_report(&e)["exit"], json!({ "kind": "timed_out" }));
    assert!(failed(e.outcome).contains("timed_out"));
}

/// An acquire that finds no environment.
mod no_env;
