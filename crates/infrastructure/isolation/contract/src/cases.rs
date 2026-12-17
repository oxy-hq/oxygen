//! The cases. Each is a plain async fn over a [`Harness`], so a backend can
//! also call one directly.

use std::time::Duration;

use oxy_isolation::Refused;

use super::*;

/// Rule 1: the grant honours the request (checked in `Harness::acquire`), and
/// a release succeeds.
pub async fn acquire_grants_what_was_asked(h: &Harness) {
    let env = h.acquire().await;
    assert!(!env.id().is_empty(), "an environment has an id");
    within("release", env.release())
        .await
        .expect("release succeeds");
}

/// Rule 1: a level the backend cannot give is refused, not weakened.
pub async fn refuses_a_level_above_the_backend(h: &Harness) {
    let Some(level) = stronger(h.isolation.backend().level) else {
        eprintln!("skipped: the backend already gives the strongest level");
        return;
    };
    let mut request = h.request();
    request.min_level = level;
    let got = within("acquire", h.isolation.acquire(request)).await;
    assert!(
        matches!(&got, Err(e) if e.refusal() == Some(Refused::Level)),
        "asked for {level:?} from a weaker backend: {:?}",
        got.map(|e| e.id().to_string())
    );
}

/// A malformed request is refused before anything is started.
pub async fn refuses_a_malformed_request(h: &Harness) {
    let mut request = h.request();
    request.ttl = Duration::ZERO;
    let got = within("acquire", h.isolation.acquire(request)).await;
    assert!(
        matches!(&got, Err(e) if e.refusal() == Some(Refused::Request)),
        "a zero ttl must be refused: {:?}",
        got.map(|e| e.id().to_string())
    );
}

/// A profile the backend has no mapping for is refused.
pub async fn refuses_an_unknown_profile(h: &Harness) {
    let mut request = h.request();
    request.profile = Profile::new("no-such-profile-for-the-contract");
    let got = within("acquire", h.isolation.acquire(request)).await;
    assert!(
        matches!(&got, Err(e) if e.refusal() == Some(Refused::Profile)),
        "an unknown profile must be refused: {:?}",
        got.map(|e| e.id().to_string())
    );
}

/// Rule 5: bytes go in and come back out unchanged, a few MiB of them, both
/// directions at once.
pub async fn stdin_round_trips_through_cat(h: &Harness) {
    let env = h.acquire().await;
    let input = noise(4 * 1024 * 1024);
    let ran = run(env.as_ref(), sh("cat"), &input).await;
    assert_eq!(
        ran.status,
        ExitStatus::Exited(0),
        "stderr: {:?}",
        lossy(&ran.stderr)
    );
    assert_eq!(ran.stdout.len(), input.len(), "every byte came back");
    assert!(ran.stdout == input, "the bytes came back unchanged");
    env.release().await.expect("release");
}

pub async fn stdout_and_stderr_are_separate(h: &Harness) {
    let env = h.acquire().await;
    let ran = run(env.as_ref(), sh("printf out; printf err >&2"), b"").await;
    assert_eq!(ran.status, ExitStatus::Exited(0));
    assert_eq!(ran.stdout, b"out");
    assert_eq!(ran.stderr, b"err");
    env.release().await.expect("release");
}

pub async fn exit_codes_propagate(h: &Harness) {
    let env = h.acquire().await;
    for code in [0, 1, 7, 42] {
        let ran = run(env.as_ref(), sh(&format!("exit {code}")), b"").await;
        assert_eq!(ran.status, ExitStatus::Exited(code));
    }
    env.release().await.expect("release");
}

pub async fn env_reaches_the_command(h: &Harness) {
    let env = h.acquire().await;
    let command = sh("printf '%s|%s' \"$ISOLATION_A\" \"$ISOLATION_B\"")
        .env("ISOLATION_A", "one two")
        .env("ISOLATION_B", "x'y\"z");
    let ran = run(env.as_ref(), command, b"").await;
    assert_eq!(ran.status, ExitStatus::Exited(0));
    assert_eq!(
        lossy(&ran.stdout),
        "one two|x'y\"z",
        "values arrive verbatim"
    );
    env.release().await.expect("release");
}

pub async fn a_command_past_its_timeout_is_killed(h: &Harness) {
    let env = h.acquire().await;
    let command = Command::new(["sleep", "600"], Duration::from_secs(2));
    let ran = run(env.as_ref(), command, b"").await;
    assert_eq!(ran.status, ExitStatus::TimedOut);
    // The environment still works after one of its commands timed out.
    let after = run(env.as_ref(), sh("printf ok"), b"").await;
    assert_eq!(after.stdout, b"ok");
    env.release().await.expect("release");
}

/// Many calls into one environment see each other's scratch files (the shape
/// of a function worker and of an agent's multi-step tool use).
pub async fn execs_share_one_environment(h: &Harness) {
    let env = h.acquire().await;
    let Some(dir) = env.grant().scratch_dir.clone() else {
        eprintln!("skipped: the profile has no scratch");
        env.release().await.expect("release");
        return;
    };
    let path = format!("{dir}/contract-marker");
    let write = Command::new(
        ["sh", "-c", "cat > \"$1\"", "sh", &path],
        Duration::from_secs(60),
    );
    let wrote = run(env.as_ref(), write, b"kept").await;
    assert_eq!(
        wrote.status,
        ExitStatus::Exited(0),
        "{}",
        lossy(&wrote.stderr)
    );
    let read = run(
        env.as_ref(),
        Command::new(["cat", &path], Duration::from_secs(60)),
        b"",
    )
    .await;
    assert_eq!(read.stdout, b"kept");
    env.release().await.expect("release");
}

/// Concurrent execs in one environment each get their own streams.
pub async fn concurrent_execs_do_not_cross(h: &Harness) {
    let env = h.acquire().await;
    let inputs: Vec<Vec<u8>> = (0..4u8)
        .map(|i| {
            let mut v = noise(256 * 1024);
            v[0] = i;
            v
        })
        .collect();
    let env_ref = env.as_ref();
    let runs = inputs.iter().map(|input| run(env_ref, sh("cat"), input));
    let results = within("concurrent execs", futures::future::join_all(runs)).await;
    for (input, ran) in inputs.iter().zip(results) {
        assert_eq!(ran.status, ExitStatus::Exited(0));
        assert!(&ran.stdout == input, "each exec got its own output back");
    }
    env.release().await.expect("release");
}

/// Rule 3: a second environment starts empty, even for the same owner.
pub async fn environments_do_not_share_scratch(h: &Harness) {
    let first = h.acquire().await;
    let Some(dir) = first.grant().scratch_dir.clone() else {
        eprintln!("skipped: the profile has no scratch");
        first.release().await.expect("release");
        return;
    };
    let mark = Command::new(
        ["sh", "-c", "printf x > \"$1/left-behind\"", "sh", &dir],
        Duration::from_secs(60),
    );
    assert!(run(first.as_ref(), mark, b"").await.status.success());
    let second = h.acquire().await;
    let dir2 = second
        .grant()
        .scratch_dir
        .clone()
        .expect("same profile, same scratch");
    let list = Command::new(["ls", "-A", &dir2], Duration::from_secs(60));
    let ran = run(second.as_ref(), list, b"").await;
    assert_eq!(ran.status, ExitStatus::Exited(0));
    assert!(
        ran.stdout.is_empty(),
        "a fresh environment's scratch is empty, found {:?}",
        lossy(&ran.stdout)
    );
    first.release().await.expect("release");
    second.release().await.expect("release");
}

/// Rule 4: release ends what is still running in it.
pub async fn release_ends_running_processes(h: &Harness) {
    let env = h.acquire().await;
    let process = within(
        "exec",
        env.exec(Command::new(["sleep", "600"], Duration::from_secs(900))),
    )
    .await
    .expect("exec");
    let IsolatedProcess {
        stdin,
        stdout,
        stderr,
        exit,
        kill: _,
    } = process;
    within("release", env.release()).await.expect("release");
    // The process ends: killed, or the environment reported gone. Either way
    // it does not run to its own end, 600 s away.
    let ended = within("the process to end after release", exit).await;
    assert!(
        !matches!(ended, Ok(ExitStatus::Exited(0))),
        "a released environment's process must not finish normally: {ended:?}"
    );
    drop((stdin, stdout, stderr));
}

/// Rule 4: the backend ends an environment nobody released, after its TTL.
pub async fn the_ttl_ends_an_unreleased_environment(h: &Harness) {
    let Some(ttl) = h.short_ttl else {
        eprintln!("skipped: no short ttl for this backend");
        return;
    };
    let mut request = h.request();
    request.ttl = ttl;
    let env = h.acquire_with(request).await;
    let process = within(
        "exec",
        env.exec(Command::new(["sleep", "600"], Duration::from_secs(900))),
    )
    .await
    .expect("exec");
    let ended = within("the ttl to end the environment", process.exit).await;
    assert!(
        !matches!(ended, Ok(ExitStatus::Exited(0))),
        "a process outlived its environment's ttl: {ended:?}"
    );
    // Release after expiry is still Ok (idempotent on the backend's side).
    within("release", env.release())
        .await
        .expect("release after the ttl");
}

/// Rule 2: where the grant enforces `Network::None`, nothing gets out.
pub async fn no_network_means_no_egress(h: &Harness) {
    let Some(probe) = h.egress_probe.clone() else {
        eprintln!("skipped: no egress probe for this backend");
        return;
    };
    let env = h.acquire().await;
    let grant = env.grant().clone();
    if grant.network != Network::None || !grant.network_enforced {
        eprintln!("skipped: the grant does not enforce Network::None");
        env.release().await.expect("release");
        return;
    }
    let ran = run(
        env.as_ref(),
        Command::new(probe, Duration::from_secs(60)),
        b"",
    )
    .await;
    assert!(
        !ran.status.success(),
        "the egress probe reached the internet from a no-network environment"
    );
    env.release().await.expect("release");
}

fn lossy(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}
