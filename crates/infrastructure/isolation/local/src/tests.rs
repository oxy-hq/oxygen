use std::sync::Arc;
use std::time::Duration;

use oxy_isolation::{
    AcquireRequest, Capabilities, Command, ExitStatus, IsolatedEnv, Isolation, IsolationError,
    Level, Network, Owner, Profile, Refused, Resources,
};
use tokio::io::AsyncReadExt;

use crate::{LocalConfig, LocalIsolation};

const BOUND: Duration = Duration::from_secs(60);

fn local() -> LocalIsolation {
    LocalIsolation::new(LocalConfig::with_defaults())
}

fn request() -> AcquireRequest {
    AcquireRequest {
        profile: Profile::new("probe"),
        resources: Resources {
            cpu_millis: 1000,
            memory_mib: 1024,
            scratch_mib: 64,
        },
        network: Network::None,
        ttl: Duration::from_secs(600),
        owner: Owner::Platform,
        min_level: Level::Process,
        purpose: "test".to_string(),
        idle_timeout: None,
        needs: Capabilities::NONE,
    }
}

async fn refusal(mutate: impl FnOnce(&mut AcquireRequest)) -> (Refused, String) {
    let mut r = request();
    mutate(&mut r);
    match local().acquire(r).await {
        Err(IsolationError::Unsupported(r)) => (r.what, r.detail),
        other => panic!(
            "expected Unsupported, got {:?}",
            other.map(|e| e.id().to_string())
        ),
    }
}

#[tokio::test]
async fn refusals_are_typed_and_say_why() {
    let (what, why) = refusal(|r| r.min_level = Level::MicroVm).await;
    assert_eq!(what, Refused::Level);
    assert!(why.contains("MicroVm"), "{why}");
    let (what, why) = refusal(|r| r.profile = Profile::new("nope")).await;
    assert_eq!(what, Refused::Profile);
    assert!(why.contains("nope"), "{why}");
    let (what, why) = refusal(|r| r.resources.memory_mib = 4096).await;
    assert_eq!(what, Refused::Resources);
    assert!(why.contains("memory_mib"), "{why}");
    let (what, why) = refusal(|r| r.ttl = Duration::ZERO).await;
    assert_eq!(what, Refused::Request);
    assert!(why.contains("ttl"), "{why}");
    let (what, why) = refusal(|r| r.needs.run_code = true).await;
    assert_eq!(what, Refused::Capability);
    assert!(why.contains("run_code"), "{why}");
}

#[tokio::test]
async fn platform_endpoints_are_refused_as_a_network() {
    use oxy_isolation::PlatformEndpoint::{Airhouse, ModelProxy};
    for network in [
        Network::Platform(vec![ModelProxy]),
        Network::PublicAnd(vec![Airhouse]),
    ] {
        let (what, _) = refusal(|r| r.network = network.clone()).await;
        assert_eq!(what, Refused::Network, "{network:?}");
    }
}

#[tokio::test]
async fn a_program_that_cannot_be_found_is_a_request_refusal() {
    let env = local().acquire(request()).await.expect("acquire");
    let got = env
        .exec(Command::new(
            ["no-such-program-xyz"],
            Duration::from_secs(5),
        ))
        .await;
    assert!(
        matches!(&got, Err(e) if e.refusal() == Some(Refused::Request)),
        "{:?}",
        got.map(|_| ())
    );
    env.release().await.expect("release");
}

#[tokio::test]
async fn the_grant_carries_the_idle_timeout_and_capabilities() {
    let mut r = request();
    r.idle_timeout = Some(Duration::from_secs(30));
    let env = local().acquire(r.clone()).await.expect("acquire");
    let g = env.grant();
    assert_eq!(g.idle_timeout, Some(Duration::from_secs(30)));
    assert!(g.capabilities.stream_stdin && !g.capabilities.reattach && !g.capabilities.run_code);
    g.satisfies(&r).expect("honours the request");
    env.release().await.expect("release");
    r.needs.reattach = true;
    let env = local().acquire(r).await.expect("acquire");
    assert!(env.grant().capabilities.reattach);
    env.release().await.expect("release");
}

#[tokio::test]
async fn the_grant_is_process_level_and_advisory() {
    let env = local().acquire(request()).await.expect("acquire");
    let g = env.grant();
    assert_eq!(g.level, Level::Process);
    assert!(!g.network_enforced && !g.resources_enforced);
    assert!(g.scratch_dir.as_deref().is_some_and(|d| d.starts_with('/')));
    env.release().await.expect("release");
}

#[tokio::test]
async fn release_deletes_the_scratch_dir_and_is_idempotent_after_ttl() {
    let env = local().acquire(request()).await.expect("acquire");
    let dir = env.grant().scratch_dir.clone().expect("scratch");
    assert!(std::path::Path::new(&dir).is_dir());
    env.release().await.expect("release");
    assert!(!std::path::Path::new(&dir).exists());
}

#[tokio::test]
async fn exec_after_release_or_ttl_is_gone() {
    let mut r = request();
    r.ttl = Duration::from_secs(1);
    let env = local().acquire(r).await.expect("acquire");
    // Wait on the condition (the environment ended), not a fixed sleep.
    let p = env
        .exec(Command::new(["sleep", "600"], Duration::from_secs(900)))
        .await
        .expect("exec");
    let status = tokio::time::timeout(BOUND, p.exit)
        .await
        .expect("ttl ends it");
    assert!(
        matches!(status, Ok(ExitStatus::Killed { .. })),
        "{status:?}"
    );
    let got = env
        .exec(Command::new(["true"], Duration::from_secs(5)))
        .await;
    assert!(
        matches!(got, Err(IsolationError::Gone(_))),
        "{:?}",
        got.map(|_| ())
    );
    env.release().await.expect("release after ttl is Ok");
}

#[tokio::test]
async fn the_command_environment_is_cleared() {
    // SAFETY-free: set a var in this process and check it does not leak.
    // (Single test touching it; the name is unique.)
    unsafe { std::env::set_var("OXY_ISOLATION_LEAK_CHECK", "leaked") };
    let env = local().acquire(request()).await.expect("acquire");
    let dir = env.grant().scratch_dir.clone().expect("scratch");
    let mut p = env
        .exec(Command::new(
            [
                "sh",
                "-c",
                "printf '%s|%s|%s' \"$OXY_ISOLATION_LEAK_CHECK\" \"$HOME\" \"$PWD\"",
            ],
            Duration::from_secs(30),
        ))
        .await
        .expect("exec");
    let mut out = String::new();
    p.stdout.read_to_string(&mut out).await.expect("read");
    assert!(p.exit.await.expect("exit").success());
    assert_eq!(out, format!("|{dir}|{dir}"));
    env.release().await.expect("release");
}

fn alive(pid: i32) -> bool {
    // SAFETY: signal 0 only checks existence.
    unsafe { libc::kill(pid, 0) == 0 }
}

#[tokio::test]
async fn dropping_an_unreleased_environment_kills_its_child() {
    let iso = Arc::new(local());
    let env = iso.acquire(request()).await.expect("acquire");
    let dir = env.grant().scratch_dir.clone().expect("scratch");
    let process = env
        .exec(Command::new(
            ["sh", "-c", "echo $$ > pid; exec sleep 600"],
            Duration::from_secs(900),
        ))
        .await
        .expect("exec");
    let pid_file = format!("{dir}/pid");
    let pid: i32 = tokio::time::timeout(BOUND, async {
        loop {
            if let Ok(s) = tokio::fs::read_to_string(&pid_file).await
                && let Ok(pid) = s.trim().parse()
            {
                break pid;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the child wrote its pid");
    assert!(alive(pid));
    drop(env);
    // The child is a zombie until its exit future reaps it; drive that.
    let status = tokio::time::timeout(BOUND, process.exit)
        .await
        .expect("exit");
    assert!(
        matches!(status, Ok(ExitStatus::Killed { .. })),
        "{status:?}"
    );
    tokio::time::timeout(BOUND, async {
        while alive(pid) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the child is gone after the drop");
    assert!(
        !std::path::Path::new(&dir).exists(),
        "scratch deleted on drop"
    );
}

fn sleeper() -> Command {
    Command::new(["sleep", "600"], Duration::from_secs(900))
}

fn reattachable() -> AcquireRequest {
    let mut r = request();
    r.needs.reattach = true;
    r
}

#[tokio::test]
async fn kill_ends_the_command_with_sigkill_and_leaves_the_environment() {
    let env = local().acquire(request()).await.expect("acquire");
    let p = env.exec(sleeper()).await.expect("exec");
    p.kill.kill();
    let status = tokio::time::timeout(BOUND, p.exit).await.expect("ends");
    assert_eq!(status, Ok(ExitStatus::Killed { signal: Some(9) }));
    let again = env
        .exec(Command::new(["true"], Duration::from_secs(5)))
        .await;
    assert!(again.is_ok(), "the environment lives on");
    env.release().await.expect("release");
}

#[tokio::test]
async fn kill_never_signals_a_group_that_is_no_longer_live() {
    let iso = local();
    let env = iso.acquire_env(request()).await.expect("acquire");
    let p = env.exec(sleeper()).await.expect("exec");
    let [pgid] = env.shared.live_groups()[..] else {
        panic!("one live group, got {:?}", env.shared.live_groups());
    };
    let signalled = std::cell::Cell::new(Vec::new());
    let record = |g| {
        let mut seen = signalled.take();
        seen.push(g);
        signalled.set(seen);
    };
    env.shared.kill_command_with(pgid + 1, record);
    assert!(
        signalled.take().is_empty(),
        "a group that is not ours is left alone"
    );
    env.shared.kill_command_with(pgid, record);
    assert_eq!(signalled.take(), [pgid], "a live group is signalled");
    // End the command, then the same pgid (which the kernel may now hand to
    // anyone) must not be signalled.
    p.kill.kill();
    tokio::time::timeout(BOUND, p.exit)
        .await
        .expect("ends")
        .expect("status");
    assert!(env.shared.live_groups().is_empty());
    env.shared.kill_command_with(pgid, record);
    assert!(
        signalled.take().is_empty(),
        "an ended command's group is never signalled"
    );
    p.kill.kill(); // and the real kill switch is a harmless no-op
    Box::new(env).release().await.expect("release");
}

#[tokio::test]
async fn the_registry_forgets_ended_environments() {
    let iso = local();
    let listed = |iso: &LocalIsolation| iso.registry.lock().unwrap().len();
    // Not re-attachable: never listed.
    let plain = iso.acquire(request()).await.expect("acquire");
    assert_eq!(listed(&iso), 0);
    plain.release().await.expect("release");
    // Released.
    let env = iso.acquire(reattachable()).await.expect("acquire");
    assert_eq!(listed(&iso), 1);
    env.release().await.expect("release");
    assert_eq!(listed(&iso), 0);
    // Past its ttl.
    let mut r = reattachable();
    r.ttl = Duration::from_secs(1);
    let env = iso.acquire_env(r).await.expect("acquire");
    tokio::time::timeout(BOUND, env.ended())
        .await
        .expect("ttl ends it");
    assert_eq!(listed(&iso), 0);
    assert!(matches!(
        iso.attach(env.id(), &Owner::Platform).await,
        Err(IsolationError::Gone(_))
    ));
    // Idle.
    let mut r = reattachable();
    r.idle_timeout = Some(Duration::from_secs(1));
    let env = iso.acquire_env(r).await.expect("acquire");
    tokio::time::timeout(BOUND, env.ended())
        .await
        .expect("idle ends it");
    assert_eq!(listed(&iso), 0);
}

#[tokio::test]
async fn attach_answers_gone_alike_for_a_stranger_and_an_unknown_id() {
    let iso = local();
    let mut r = reattachable();
    r.owner = Owner::Org(oxy_isolation::Uuid::from_bytes([7; 16]));
    let env = iso.acquire(r).await.expect("acquire");
    let stranger = iso
        .attach(env.id(), &Owner::Platform)
        .await
        .err()
        .expect("refused");
    let unknown = iso
        .attach("local-nope", &Owner::Platform)
        .await
        .err()
        .expect("refused");
    assert!(matches!(stranger, IsolationError::Gone(_)));
    assert!(matches!(unknown, IsolationError::Gone(_)));
    // Same shape of message, naming only what the caller itself supplied.
    assert_eq!(
        stranger.to_string().replace(env.id(), "ID"),
        unknown.to_string().replace("local-nope", "ID")
    );
    env.release().await.expect("release");
}

#[tokio::test]
async fn dropping_a_reattachable_handle_leaves_it_and_release_ends_it() {
    let iso = local();
    let env = iso.acquire_env(reattachable()).await.expect("acquire");
    let id = env.id().to_string();
    let dir = env.grant().scratch_dir.clone().expect("scratch");
    let long = env.exec(sleeper()).await.expect("exec");
    drop(env);
    assert!(
        std::path::Path::new(&dir).is_dir(),
        "scratch survives the drop"
    );
    let again = iso
        .attach(&id, &Owner::Platform)
        .await
        .expect("still there");
    let ran = again
        .exec(Command::new(["true"], Duration::from_secs(5)))
        .await
        .expect("exec");
    assert!(ran.exit.await.expect("exit").success());
    again
        .release()
        .await
        .expect("release from the second handle");
    let status = tokio::time::timeout(BOUND, long.exit).await.expect("ends");
    assert!(
        matches!(status, Ok(ExitStatus::Killed { .. })),
        "{status:?}"
    );
    assert!(!std::path::Path::new(&dir).exists());
    assert!(matches!(
        iso.attach(&id, &Owner::Platform).await,
        Err(IsolationError::Gone(_))
    ));
}

#[tokio::test]
async fn a_long_running_command_is_use_not_idleness() {
    let mut r = request();
    r.idle_timeout = Some(Duration::from_secs(1));
    let env = local().acquire_env(r).await.expect("acquire");
    // Three idle timeouts' worth of running command.
    let p = env
        .exec(Command::new(["sleep", "3"], Duration::from_secs(60)))
        .await
        .expect("exec");
    let status = tokio::time::timeout(BOUND, p.exit).await.expect("ends");
    assert_eq!(
        status,
        Ok(ExitStatus::Exited(0)),
        "the idle timer left a busy environment alone"
    );
    // The command's end is activity: still alive right after it.
    let after = env
        .exec(Command::new(["true"], Duration::from_secs(5)))
        .await;
    assert!(after.is_ok(), "{:?}", after.as_ref().map(|_| ()));
    // A command nobody waits on still counts as running: let it go.
    drop(after);
    // With nothing running, it ends on its own.
    tokio::time::timeout(BOUND, env.ended())
        .await
        .expect("idle ends it");
    let got = env
        .exec(Command::new(["true"], Duration::from_secs(5)))
        .await;
    assert!(matches!(got, Err(IsolationError::Gone(_))));
}

#[tokio::test]
async fn an_abandoned_command_does_not_hold_the_environment_busy() {
    let mut r = request();
    r.idle_timeout = Some(Duration::from_secs(1));
    let env = local().acquire_env(r).await.expect("acquire");
    let p = env.exec(sleeper()).await.expect("exec");
    drop(p);
    tokio::time::timeout(BOUND, env.ended())
        .await
        .expect("idle ends it");
}

#[tokio::test]
async fn a_commands_background_processes_end_with_it() {
    let env = local().acquire(request()).await.expect("acquire");
    // The background sleep inherits stdout: while it lives, the pipe stays
    // open and nothing that drains the output can finish.
    let process = env
        .exec(Command::new(
            ["sh", "-c", "sleep 600 & echo started"],
            Duration::from_secs(900),
        ))
        .await
        .expect("exec");
    let done = tokio::time::timeout(BOUND, oxy_isolation::io::collect(process, b"", 1024))
        .await
        .expect("the output ends when the command does, background and all")
        .expect("collect");
    assert_eq!(done.status, ExitStatus::Exited(0));
    assert_eq!(done.stdout, b"started\n");
    env.release().await.expect("release");
}
