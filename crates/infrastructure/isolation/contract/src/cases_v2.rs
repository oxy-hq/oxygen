//! The cases for what port v2 added: kill, files, idle timeout, re-attach,
//! capabilities, no ambient credentials.

use std::time::Duration;

use std::time::Instant;

use oxy_isolation::{Capabilities, Language, MAX_FILE_BYTES, PlatformEndpoint, Refused};

use super::*;

/// Asserts `got` is a refusal of kind `what`.
fn assert_refused<T>(got: Result<T, IsolationError>, what: Refused, context: &str) {
    match got {
        Err(IsolationError::Unsupported(refusal)) if refusal.what == what => {}
        Err(other) => panic!("{context}: expected a {what:?} refusal, got {other:?}"),
        Ok(_) => panic!("{context}: expected a {what:?} refusal, got success"),
    }
}

/// Exec cancel: the kill switch ends a running command (and what it started)
/// at once, and the environment stays usable.
pub async fn kill_ends_a_running_command(h: &Harness) {
    let env = h.acquire().await;
    let process = within("exec", env.exec(sh("sleep 600 & sleep 600; wait")))
        .await
        .expect("exec");
    let kill = process.kill.clone();
    let collecting = tokio::spawn(drive(process, b""));
    kill.kill();
    let ran = within("the killed command to end", collecting)
        .await
        .expect("join")
        .expect("drive");
    assert!(
        matches!(ran.status, ExitStatus::Killed { .. }),
        "a killed command reports Killed, got {:?}",
        ran.status
    );
    let after = run(env.as_ref(), sh("printf ok"), b"").await;
    assert_eq!(
        after.stdout, b"ok",
        "the environment outlives a killed command"
    );
    env.release().await.expect("release");
}

/// Files in and out: put, list, get, in the output directory convention.
pub async fn files_round_trip(h: &Harness) {
    let env = h.acquire().await;
    let Some(out) = env.grant().output_dir() else {
        eprintln!("skipped: the profile has no scratch");
        env.release().await.expect("release");
        return;
    };
    let body = noise(3 * 1024 * 1024 + 7);
    let path = format!("{out}/nested/result.bin");
    within("put_file", env.put_file(&path, &body))
        .await
        .expect("put_file");
    within("put_file", env.put_file(&format!("{out}/.hidden"), b"h"))
        .await
        .expect("put_file");
    let got = within("get_file", env.get_file(&path, MAX_FILE_BYTES))
        .await
        .expect("get_file");
    if got != body {
        let seen = run(
            env.as_ref(),
            Command::new(["wc", "-c", &path], Duration::from_secs(60)),
            b"",
        )
        .await;
        let first = got.iter().zip(&body).position(|(a, b)| a != b);
        panic!(
            "the file came back changed: put {} bytes, got {} back, first differing byte {first:?}; in the environment: {}",
            body.len(),
            got.len(),
            String::from_utf8_lossy(&seen.stdout).trim(),
        );
    }
    let listed = within("list", env.list(&out)).await.expect("list");
    let names: Vec<(&str, bool)> = listed.iter().map(|e| (e.name.as_str(), e.is_dir)).collect();
    assert_eq!(names, [(".hidden", false), ("nested", true)]);
    let nested = within("list", env.list(&format!("{out}/nested")))
        .await
        .expect("list");
    assert_eq!(nested.len(), 1);
    assert_eq!(nested[0].size, body.len() as u64);
    // A program sees the same files.
    let seen = run(
        env.as_ref(),
        Command::new(["cat", &path], Duration::from_secs(60)),
        b"",
    )
    .await;
    assert!(seen.stdout == body, "exec sees what put_file wrote");
    env.release().await.expect("release");
}

/// Files are capped, confined to scratch, and a missing one says so.
pub async fn files_are_bounded(h: &Harness) {
    let env = h.acquire().await;
    let Some(scratch) = env.grant().scratch_dir.clone() else {
        eprintln!("skipped: the profile has no scratch");
        env.release().await.expect("release");
        return;
    };
    let path = format!("{scratch}/ten");
    env.put_file(&path, b"0123456789").await.expect("put_file");
    assert_refused(
        env.get_file(&path, 9).await,
        Refused::Limit,
        "a file past max_bytes",
    );
    assert_eq!(
        env.get_file(&path, 10).await.expect("at the cap"),
        b"0123456789"
    );
    for outside in ["/etc/passwd", &format!("{scratch}/../escape"), "relative"] {
        assert_refused(env.get_file(outside, 10).await, Refused::Request, outside);
        assert_refused(env.put_file(outside, b"x").await, Refused::Request, outside);
    }
    let missing = env.get_file(&format!("{scratch}/no-such-file"), 10).await;
    assert!(
        matches!(missing, Err(IsolationError::NotFound(_))),
        "a missing file is NotFound: {missing:?}"
    );
    env.release().await.expect("release");
}

/// An environment nobody uses ends after its idle timeout, well before its
/// TTL; one in use does not.
pub async fn an_idle_environment_ends(h: &Harness) {
    let Some(idle) = h.short_idle else {
        eprintln!("skipped: no short idle timeout for this backend");
        return;
    };
    let mut request = h.request();
    request.idle_timeout = Some(idle);
    let env = h.acquire_with(request).await;
    // In use: a command running past the idle timeout is not idleness.
    let secs = idle.as_secs() + 5;
    let busy = run(env.as_ref(), sh(&format!("sleep {secs}; printf done")), b"").await;
    assert_eq!(
        busy.stdout, b"done",
        "a running command keeps its environment"
    );
    // Idle: poll until exec answers Gone.
    let gone = within("the idle timeout to end the environment", async {
        loop {
            tokio::time::sleep(idle / 2).await;
            match env.exec(sh("true")).await {
                Err(IsolationError::Gone(_)) => return,
                Ok(process) => {
                    let _ = drive(process, b"").await;
                }
                Err(other) => panic!("expected Gone after idling, got {other}"),
            }
            // Each probe is itself use, so back off past the idle timeout.
            tokio::time::sleep(idle + idle / 2).await;
        }
    });
    gone.await;
    within("release", env.release())
        .await
        .expect("release after idling out");
}

/// A stored id re-attaches from a fresh handle; another owner gets nothing.
pub async fn attach_finds_the_same_environment(h: &Harness) {
    if !h.isolation.backend().capabilities.reattach {
        let got = h.isolation.attach("anything", &Owner::Platform).await;
        assert_refused(got, Refused::Capability, "attach without the capability");
        return;
    }
    let mut request = h.request();
    request.owner = TENANT_A;
    request.needs.reattach = true;
    let first = h.acquire_with(request).await;
    let id = first.id().to_string();
    let Some(scratch) = first.grant().scratch_dir.clone() else {
        eprintln!("skipped: the profile has no scratch");
        first.release().await.expect("release");
        return;
    };
    first
        .put_file(&format!("{scratch}/mark"), b"same")
        .await
        .expect("put_file");
    let again = within("attach", h.isolation.attach(&id, &TENANT_A))
        .await
        .expect("the owner re-attaches");
    assert_eq!(again.id(), id);
    assert_eq!(
        again
            .get_file(&format!("{scratch}/mark"), 10)
            .await
            .expect("get"),
        b"same"
    );
    let stranger = h.isolation.attach(&id, &TENANT_B).await;
    assert!(
        matches!(stranger, Err(IsolationError::Gone(_))),
        "another tenant must not learn it exists: {:?}",
        stranger.map(|e| e.id().to_string())
    );
    drop(first);
    again
        .release()
        .await
        .expect("release through the re-attached handle");
    let after = h.isolation.attach(&id, &TENANT_A).await;
    assert!(
        matches!(after, Err(IsolationError::Gone(_))),
        "released is gone"
    );
}

/// A capability the backend lacks is refused at acquire, typed.
pub async fn refuses_a_capability_it_lacks(h: &Harness) {
    let has = h.isolation.backend().capabilities;
    let mut needs = Capabilities::NONE;
    if !has.run_code {
        needs.run_code = true;
    } else if !has.reattach {
        needs.reattach = true;
    } else if !has.stream_stdin {
        needs.stream_stdin = true;
    } else {
        eprintln!("skipped: the backend has every capability");
        return;
    }
    let mut request = h.request();
    request.needs = needs;
    assert_refused(
        h.isolation.acquire(request).await,
        Refused::Capability,
        "a missing capability",
    );
    if !has.run_code {
        let env = h.acquire().await;
        let got = env
            .run_code(Language::Python, "1", Duration::from_secs(10))
            .await;
        assert_refused(got, Refused::Capability, "run_code without the capability");
        env.release().await.expect("release");
    }
}

/// A network intent the backend cannot enforce is refused, typed, never
/// granted weaker.
pub async fn refuses_a_network_it_cannot_hold(h: &Harness) {
    let asks = [
        Network::None,
        Network::PublicOnly,
        Network::AllowList(vec!["example.com".to_string()]),
        Network::Platform(vec![PlatformEndpoint::ModelProxy]),
        Network::PublicAnd(vec![PlatformEndpoint::Airhouse]),
    ];
    for network in asks {
        let mut request = h.request();
        request.network = network.clone();
        match within("acquire", h.isolation.acquire(request.clone())).await {
            Ok(env) => {
                if let Err(why) = env.grant().satisfies(&request) {
                    panic!("granted something else for {network:?}: {why}");
                }
                env.release().await.expect("release");
            }
            Err(IsolationError::Unsupported(r))
                if matches!(r.what, Refused::Network | Refused::Profile) => {}
            Err(other) => panic!("{network:?}: expected a grant or a typed refusal, got {other}"),
        }
    }
}

/// No credential reaches a program: no cloud or cluster identity, no Oxy
/// secret in its environment.
pub async fn no_ambient_credentials(h: &Harness) {
    let env = h.acquire().await;
    let script = r#"
found=""
for f in /var/run/secrets/kubernetes.io/serviceaccount/token \
         /var/run/secrets/eks.amazonaws.com/serviceaccount/token \
         /var/run/secrets/pods.eks.amazonaws.com/serviceaccount/eks-pod-identity-token \
         "$HOME/.aws/credentials" "$HOME/.kube/config" "$HOME/.config/gcloud"; do
  [ -e "$f" ] && found="$found file:$f"
done
for v in $(env | sed 's/=.*//'); do
  case "$v" in
    AWS_*|OXY_*|DATABASE_URL|GOOGLE_APPLICATION_CREDENTIALS|AZURE_*|*_TOKEN|*_SECRET|*_PASSWORD|*_API_KEY)
      found="$found env:$v";;
  esac
done
printf '%s' "$found""#;
    let ran = run(env.as_ref(), sh(script), b"").await;
    assert_eq!(
        ran.status,
        ExitStatus::Exited(0),
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    assert!(
        ran.stdout.is_empty(),
        "credentials reachable inside the environment:{}",
        String::from_utf8_lossy(&ran.stdout)
    );
    env.release().await.expect("release");
}

const TENANT_A: Owner = Owner::Workspace {
    org: uuid_const(0x0a),
    workspace: uuid_const(0x1a),
};
const TENANT_B: Owner = Owner::Workspace {
    org: uuid_const(0x0b),
    workspace: uuid_const(0x1b),
};

const fn uuid_const(tag: u8) -> oxy_isolation::Uuid {
    oxy_isolation::Uuid::from_bytes([tag; 16])
}

/// Acquire time, reported every run, and held to the backend's bar when it
/// has one (a warm pool: under a second, what a scheduled start needs). The
/// median of five, so one cold start does not fail it.
pub async fn acquire_is_fast(h: &Harness) {
    let mut took = Vec::new();
    for _ in 0..5 {
        let started = Instant::now();
        let env = h.acquire().await;
        took.push(started.elapsed());
        env.release().await.expect("release");
    }
    took.sort();
    let median = took[took.len() / 2];
    eprintln!(
        "acquire on {}: median {median:?}, min {:?}, max {:?}",
        h.isolation.backend().name,
        took[0],
        took[took.len() - 1]
    );
    if let Some(bar) = h.acquire_bar {
        assert!(
            median <= bar,
            "median acquire {median:?} is over the bar of {bar:?}"
        );
    }
}
