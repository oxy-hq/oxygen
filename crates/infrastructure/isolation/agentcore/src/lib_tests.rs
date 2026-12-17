use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use oxy_isolation::{
    Command, ExitStatus, Language, Network, PlatformEndpoint, Profile, Resources, Uuid,
};
use tokio::io::AsyncReadExt;

use super::*;

type Reply = Box<dyn Fn(&str) -> Option<ToolOutput> + Send + Sync>;

/// A plane that records its calls and answers `command` from a closure; a
/// `None` answer never returns, like a command that runs on.
struct Fake {
    calls: Mutex<Vec<String>>,
    reply: Reply,
    session: Mutex<Option<SessionInfo>>,
}

impl Fake {
    fn new(reply: Reply) -> Arc<Self> {
        Arc::new(Self {
            calls: Mutex::new(Vec::new()),
            reply,
            session: Mutex::new(None),
        })
    }

    fn log(&self, line: String) {
        self.calls.lock().unwrap().push(line);
    }

    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
}

#[async_trait]
impl Plane for Fake {
    async fn start(&self, interpreter: &str, name: &str, secs: i32) -> Result<String, PlaneError> {
        self.log(format!("start {interpreter} {name:?} {secs}"));
        Ok("sess1".to_string())
    }

    async fn stop(&self, _: &str, session: &str) -> Result<(), PlaneError> {
        self.log(format!("stop {session}"));
        Ok(())
    }

    async fn describe(&self, _: &str, _: &str) -> Result<SessionInfo, PlaneError> {
        self.session
            .lock()
            .unwrap()
            .clone()
            .ok_or_else(|| PlaneError::NotFound("no session".into()))
    }

    async fn command(&self, _: &str, _: &str, command: &str) -> Result<ToolOutput, PlaneError> {
        self.log(format!(
            "command {}",
            command.chars().take(40).collect::<String>()
        ));
        match (self.reply)(command) {
            Some(out) => Ok(out),
            None => std::future::pending().await,
        }
    }

    async fn command_task(&self, i: &str, s: &str, c: &str) -> Result<ToolOutput, PlaneError> {
        self.log("task".to_string());
        self.command(i, s, c).await
    }

    async fn code(&self, _: &str, _: &str, code: &str) -> Result<ToolOutput, PlaneError> {
        Ok(ToolOutput {
            stdout: code.to_string(),
            ..ToolOutput::default()
        })
    }

    async fn write_text(&self, _: &str, _: &str, path: &str, text: &str) -> Result<(), PlaneError> {
        self.log(format!("write {path} {text}"));
        Ok(())
    }
}

fn config() -> AgentCoreConfig {
    AgentCoreConfig {
        region: None,
        profiles: HashMap::from([(
            "probe".to_string(),
            AgentCoreProfile {
                interpreter: "interp-1".to_string(),
                // No measured mode enforces an intent; the fake stands for one
                // that would, so the rest of the backend can be tested.
                mode: Mode::Sandbox,
                network: Some(Network::None),
                resources: Resources {
                    cpu_millis: 2000,
                    memory_mib: 8000,
                    scratch_mib: 4000,
                },
            },
        )]),
    }
}

fn request() -> AcquireRequest {
    AcquireRequest {
        profile: Profile::new("probe"),
        resources: Resources {
            cpu_millis: 1000,
            memory_mib: 1024,
            scratch_mib: 256,
        },
        network: Network::None,
        ttl: Duration::from_secs(600),
        idle_timeout: None,
        owner: Owner::Platform,
        min_level: Level::MicroVm,
        purpose: "test".to_string(),
        needs: Capabilities::NONE,
    }
}

fn ran(rc: i32, out: &str, err: &str) -> Option<ToolOutput> {
    use base64::Engine;
    let b = |s: &str| base64::engine::general_purpose::STANDARD.encode(s);
    Some(ToolOutput {
        stdout: format!(
            "OXY1 rc={rc}\r\nOXY1 out={}\r\nOXY1 err={}\r\n",
            b(out),
            b(err)
        ),
        ..ToolOutput::default()
    })
}

fn refusal(request: AcquireRequest) -> Option<Refused> {
    check_request(&config(), &request)
        .err()
        .and_then(|e| e.refusal())
}

#[test]
fn what_the_service_cannot_hold_is_refused_with_the_right_kind() {
    let with = |f: &dyn Fn(&mut AcquireRequest)| {
        let mut r = request();
        f(&mut r);
        refusal(r)
    };
    assert_eq!(with(&|_| {}), None);
    assert_eq!(
        with(&|r| r.idle_timeout = Some(Duration::from_secs(30))),
        Some(Refused::Ttl)
    );
    assert_eq!(
        with(&|r| r.ttl = Duration::from_millis(500)),
        Some(Refused::Ttl)
    );
    assert_eq!(
        with(&|r| r.ttl = Duration::from_millis(1500)),
        Some(Refused::Ttl)
    );
    assert_eq!(
        with(&|r| r.network = Network::PublicOnly),
        Some(Refused::Network)
    );
    assert_eq!(
        with(&|r| r.network = Network::AllowList(vec!["example.com".into()])),
        Some(Refused::Network)
    );
    assert_eq!(
        with(&|r| r.network = Network::Platform(vec![PlatformEndpoint::ModelProxy])),
        Some(Refused::Network)
    );
    assert_eq!(
        with(&|r| r.resources.memory_mib = 16_000),
        Some(Refused::Resources)
    );
    assert_eq!(
        with(&|r| r.profile = Profile::new("other")),
        Some(Refused::Profile)
    );
    assert_eq!(
        with(&|r| r.needs.stream_stdin = true),
        Some(Refused::Capability)
    );
    assert_eq!(with(&|r| r.ttl = Duration::ZERO), Some(Refused::Request));
}

#[tokio::test]
async fn acquire_starts_a_session_with_the_ttl_and_the_owner_and_grants_what_was_asked() {
    let fake = Fake::new(Box::new(|_| None));
    let port = AgentCoreIsolation::with_plane(config(), fake.clone());
    let owner = Owner::Workspace {
        org: Uuid::from_bytes([1; 16]),
        workspace: Uuid::from_bytes([2; 16]),
    };
    let mut req = request();
    req.owner = owner;
    let env = port.acquire(req.clone()).await.expect("acquire");
    env.grant()
        .satisfies(&req)
        .expect("the grant honours the request");
    assert_eq!(env.id(), "interp-1/sess1");
    let start = &fake.calls()[0];
    assert!(
        start.starts_with("start interp-1 \"oxy ws 01010101"),
        "{start}"
    );
    assert!(start.ends_with(" 600"), "{start}");
    env.release().await.expect("release");
    assert!(fake.calls().contains(&"stop sess1".to_string()));
}

#[tokio::test]
async fn exec_returns_separate_streams_and_the_exit_code() {
    let fake = Fake::new(Box::new(|_| ran(7, "out", "err")));
    let port = AgentCoreIsolation::with_plane(config(), fake.clone());
    let env = port.acquire(request()).await.unwrap();
    let mut p = env
        .exec(Command::new(["sh", "-c", "x"], Duration::from_secs(30)))
        .await
        .unwrap();
    drop(p.stdin);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    p.stdout.read_to_end(&mut out).await.unwrap();
    p.stderr.read_to_end(&mut err).await.unwrap();
    assert_eq!(p.exit.await.unwrap(), ExitStatus::Exited(7));
    assert_eq!((out, err), (b"out".to_vec(), b"err".to_vec()));
    env.release().await.unwrap();
}

#[tokio::test]
async fn stdin_is_staged_as_base64_before_the_command_runs() {
    let fake = Fake::new(Box::new(|_| ran(0, "", "")));
    let port = AgentCoreIsolation::with_plane(config(), fake.clone());
    let env = port.acquire(request()).await.unwrap();
    env.put_file("/tmp/scratch/out/a", b"hi")
        .await
        .expect("put_file");
    let calls = fake.calls();
    let write = calls
        .iter()
        .position(|c| c.starts_with("write .oxy-in/"))
        .expect("staged");
    assert!(calls[write].ends_with(" aGk="), "{}", calls[write]);
    assert!(calls[write + 1].starts_with("command bash -c"), "{calls:?}");
    env.release().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_command_past_its_timeout_is_killed_by_marker_and_reports_timed_out() {
    let fake = Fake::new(Box::new(|c| {
        if c.contains("ISOLATION_EXEC_ID=$1") {
            ran(0, "", "")
        } else {
            None
        }
    }));
    let port = AgentCoreIsolation::with_plane(config(), fake.clone());
    let env = port.acquire(request()).await.unwrap();
    let mut p = env
        .exec(Command::new(["sleep", "600"], Duration::from_secs(2)))
        .await
        .unwrap();
    drop(p.stdin);
    assert_eq!(p.exit.await.unwrap(), ExitStatus::TimedOut);
    assert!(
        fake.calls().iter().any(|c| c.contains("for round in 1 2")),
        "{:?}",
        fake.calls()
    );
    let mut rest = Vec::new();
    p.stdout.read_to_end(&mut rest).await.unwrap();
    env.release().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn kill_and_release_end_a_running_command() {
    let fake = Fake::new(Box::new(|c| {
        if c.contains("ISOLATION_EXEC_ID=$1") {
            ran(0, "", "")
        } else {
            None
        }
    }));
    let port = AgentCoreIsolation::with_plane(config(), fake.clone());
    let env = port.acquire(request()).await.unwrap();
    let p = env
        .exec(Command::new(["sleep", "600"], Duration::from_secs(900)))
        .await
        .unwrap();
    drop(p.stdin);
    p.kill.kill();
    assert_eq!(
        p.exit.await.unwrap(),
        ExitStatus::Killed { signal: Some(9) }
    );
    let q = env
        .exec(Command::new(["sleep", "600"], Duration::from_secs(900)))
        .await
        .unwrap();
    drop(q.stdin);
    env.release().await.unwrap();
    assert_eq!(q.exit.await.unwrap(), ExitStatus::Killed { signal: None });
}

#[tokio::test]
async fn a_command_past_the_request_limit_runs_as_a_task() {
    let fake = Fake::new(Box::new(|_| ran(0, "late", "")));
    let port = AgentCoreIsolation::with_plane(config(), fake.clone());
    let env = port.acquire(request()).await.unwrap();
    let p = env
        .exec(Command::new(["true"], Duration::from_secs(20 * 60)))
        .await
        .unwrap();
    drop(p.stdin);
    assert_eq!(p.exit.await.unwrap(), ExitStatus::Exited(0));
    assert!(
        fake.calls().contains(&"task".to_string()),
        "{:?}",
        fake.calls()
    );
    env.release().await.unwrap();
}

fn info(name: &str, age: i64, timeout: i64, ready: bool) -> SessionInfo {
    SessionInfo {
        name: name.to_string(),
        created_at_unix: chrono::Utc::now().timestamp() - age,
        timeout_secs: timeout,
        ready,
    }
}

#[tokio::test]
async fn attach_gives_the_session_to_its_owner_only() {
    let fake = Fake::new(Box::new(|_| None));
    let port = AgentCoreIsolation::with_plane(config(), fake.clone());
    let owner = Owner::Org(Uuid::from_bytes([9; 16]));
    let other = Owner::Org(Uuid::from_bytes([8; 16]));
    let gone =
        |r: Result<Box<dyn IsolatedEnv>, IsolationError>| matches!(r, Err(IsolationError::Gone(_)));
    let id = "interp-1/sess1";
    assert!(gone(port.attach(id, &owner).await), "unknown session");
    *fake.session.lock().unwrap() = Some(info(&owner_name(&owner), 10, 600, true));
    assert!(port.attach(id, &owner).await.is_ok());
    assert!(gone(port.attach(id, &other).await), "another owner");
    assert!(
        gone(port.attach("other-interp/sess1", &owner).await),
        "an interpreter not served"
    );
    assert!(gone(port.attach("nonsense", &owner).await));
    *fake.session.lock().unwrap() = Some(info(&owner_name(&owner), 10, 600, false));
    assert!(gone(port.attach(id, &owner).await), "terminated");
    *fake.session.lock().unwrap() = Some(info(&owner_name(&owner), 700, 600, true));
    assert!(gone(port.attach(id, &owner).await), "past its timeout");
}

#[tokio::test]
async fn run_code_reports_the_interpreters_output() {
    let port = AgentCoreIsolation::with_plane(config(), Fake::new(Box::new(|_| None)));
    let env = port.acquire(request()).await.unwrap();
    let r = env
        .run_code(Language::Python, "print(1)", Duration::from_secs(5))
        .await
        .unwrap();
    assert_eq!(r.stdout, b"print(1)");
    assert!(!r.raised);
    env.release().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_command_whose_stdin_is_never_closed_does_not_start_and_release_ends_it() {
    let fake = Fake::new(Box::new(|_| ran(0, "", "")));
    let port = AgentCoreIsolation::with_plane(config(), fake.clone());
    let env = port.acquire(request()).await.unwrap();
    let p = env
        .exec(Command::new(["sleep", "600"], Duration::from_secs(900)))
        .await
        .unwrap();
    let _held = p.stdin;
    env.release().await.unwrap();
    assert_eq!(p.exit.await.unwrap(), ExitStatus::Killed { signal: None });
    assert!(
        fake.calls().iter().all(|c| !c.starts_with("command")),
        "nothing was sent: {:?}",
        fake.calls()
    );
}

#[tokio::test(start_paused = true)]
async fn the_session_timeout_ends_a_command_still_waiting_for_its_input() {
    let fake = Fake::new(Box::new(|_| None));
    let port = AgentCoreIsolation::with_plane(config(), fake.clone());
    let mut req = request();
    req.ttl = Duration::from_secs(60);
    let env = port.acquire(req).await.unwrap();
    let p = env
        .exec(Command::new(["sleep", "600"], Duration::from_secs(900)))
        .await
        .unwrap();
    let _held = p.stdin;
    assert_eq!(p.exit.await.unwrap(), ExitStatus::Killed { signal: None });
    env.release().await.unwrap();
}

/// Measured 2026-12-17: a `SANDBOX` interpreter still reaches S3 and the
/// metadata service, a `PUBLIC` one the metadata service. Neither enforces any
/// of the port's network intents, so a profile from configuration is granted
/// none of them: the backend fails closed.
#[test]
fn no_measured_interpreter_mode_is_granted_a_network_intent() {
    let config = AgentCoreConfig {
        region: None,
        profiles: config::parse_profiles("probe=interp-1:sandbox,web=interp-2:public").unwrap(),
    };
    let intents = [
        Network::None,
        Network::PublicOnly,
        Network::AllowList(vec!["example.com".into()]),
        Network::Platform(vec![PlatformEndpoint::ModelProxy]),
    ];
    for profile in ["probe", "web"] {
        for network in &intents {
            let mut r = request();
            r.profile = Profile::new(profile);
            r.network = network.clone();
            let refused = check_request(&config, &r).err().and_then(|e| e.refusal());
            assert_eq!(
                refused,
                Some(Refused::Network),
                "profile {profile} was granted {network:?}"
            );
        }
    }
}
