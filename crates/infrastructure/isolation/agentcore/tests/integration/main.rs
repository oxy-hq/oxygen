//! One grouped integration binary. Every case runs against the live AgentCore
//! service, so each is skipped (and says so) unless `OXY_ISOLATION_AGENTCORE_TEST=1`.
//! Credentials come from the default AWS chain; the code interpreter from
//! `OXY_ISOLATION_PROFILES` (`probe=<id>:sandbox`) and the region from
//! `OXY_ISOLATION_AGENTCORE_REGION`.
//!
//! No measured interpreter mode enforces a network intent, so the backend
//! grants none and both live cases skip, saying so. They ran, with a `SANDBOX`
//! interpreter accepted as `None`, at d14d6277e (2026-12-17); the numbers are
//! in `internal-docs/isolation-port.md`, "Amazon Bedrock AgentCore".

mod contract {
    use std::sync::Arc;
    use std::time::Duration;

    use oxy_isolation::Profile;
    use oxy_isolation_agentcore::{AgentCoreConfig, AgentCoreIsolation};
    use oxy_isolation_contract::Harness;

    fn build() -> Option<Harness> {
        // What `oxy-server`'s `main` does first: the workspace enables both
        // rustls providers, so the process must name one.
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let var = |name: &str| std::env::var(name).ok();
        let config = AgentCoreConfig::from_values(
            var("OXY_ISOLATION_AGENTCORE_REGION").as_deref(),
            var("OXY_ISOLATION_PROFILES").as_deref(),
        )
        .expect("the isolation config env");
        let probe = config
            .profiles
            .get("probe")
            .expect("a probe profile")
            .clone();
        let Some(network) = probe.network else {
            eprintln!(
                "skipped: a {:?} code interpreter still reaches {}, so the backend grants no \
                 network intent and every acquire is refused",
                probe.mode,
                probe.mode.residual()
            );
            return None;
        };
        Some(Harness {
            isolation: Arc::new(AgentCoreIsolation::new(config)),
            profile: Profile::new(Profile::PROBE),
            // The suite asks for what the profile gives, the way the kube
            // harness does; the service's sessions are one fixed size.
            resources: oxy_isolation::Resources {
                cpu_millis: 1000,
                memory_mib: 1024,
                scratch_mib: 256,
            },
            network,
            short_ttl: Some(Duration::from_secs(60)),
            // A session has no idle timeout: the case is skipped by design.
            short_idle: None,
            acquire_bar: Some(Duration::from_secs(1)),
            // No measured mode is granted `PublicOnly`, and the service has no
            // address of ours to try.
            public_profile: None,
            blocked_endpoints: Vec::new(),
            egress_probe: Some(
                [
                    "sh",
                    "-c",
                    "curl -sS -m 5 -o /dev/null https://checkip.amazonaws.com",
                ]
                .map(String::from)
                .to_vec(),
            ),
        })
    }

    fn live_harness() -> Option<Harness> {
        if std::env::var("OXY_ISOLATION_AGENTCORE_TEST").as_deref() != Ok("1") {
            return None;
        }
        build()
    }

    oxy_isolation_contract::contract_tests!(live_harness());
}

/// Not a contract case: the numbers a trial reports, printed and never
/// asserted (`--no-capture` shows them): acquire, then exec of `true` and of a
/// small loop, over `OXY_ISOLATION_AGENTCORE_SAMPLES` (default 10) environments.
mod measure {
    use std::time::{Duration, Instant};

    use oxy_isolation::{
        AcquireRequest, Capabilities, Command, IsolatedEnv, Isolation, Level, Network, Owner,
        Profile, Resources,
    };
    use oxy_isolation_agentcore::{AgentCoreConfig, AgentCoreIsolation};
    use oxy_isolation_contract::{Ran, run};

    fn stats(label: &str, mut v: Vec<Duration>) {
        v.sort();
        eprintln!(
            "{label}: n={} median {:?} min {:?} max {:?}",
            v.len(),
            v[v.len() / 2],
            v[0],
            v[v.len() - 1]
        );
    }

    async fn timed(env: &dyn IsolatedEnv, argv: &[&str]) -> (Duration, Ran) {
        let started = Instant::now();
        let ran = run(
            env,
            Command::new(argv.iter().copied(), Duration::from_secs(60)),
            b"",
        )
        .await;
        (started.elapsed(), ran)
    }

    /// The backend and the network its probe profile is granted, or `None`
    /// (saying why) when the live service is off or the profile is granted none.
    fn live() -> Option<(AgentCoreIsolation, Network)> {
        if std::env::var("OXY_ISOLATION_AGENTCORE_TEST").as_deref() != Ok("1") {
            eprintln!("skipped: the live AgentCore service is not enabled here");
            return None;
        }
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let var = |name: &str| std::env::var(name).ok();
        let config = AgentCoreConfig::from_values(
            var("OXY_ISOLATION_AGENTCORE_REGION").as_deref(),
            var("OXY_ISOLATION_PROFILES").as_deref(),
        )
        .expect("the isolation config env");
        let probe = config.profiles.get("probe").expect("a probe profile");
        let Some(network) = probe.network.clone() else {
            eprintln!(
                "skipped: a {:?} code interpreter enforces no network intent",
                probe.mode
            );
            return None;
        };
        Some((AgentCoreIsolation::new(config), network))
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn latency() {
        let Some((port, network)) = live() else {
            return;
        };
        let samples: usize = std::env::var("OXY_ISOLATION_AGENTCORE_SAMPLES")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(10);
        let (mut acquire, mut release, mut truth, mut script) = (vec![], vec![], vec![], vec![]);
        for _ in 0..samples {
            let request = AcquireRequest {
                profile: Profile::new(Profile::PROBE),
                resources: Resources {
                    cpu_millis: 1000,
                    memory_mib: 1024,
                    scratch_mib: 256,
                },
                network: network.clone(),
                ttl: Duration::from_secs(300),
                idle_timeout: None,
                owner: Owner::Platform,
                min_level: Level::MicroVm,
                purpose: "measure".to_string(),
                needs: Capabilities::NONE,
            };
            let started = Instant::now();
            let env = port.acquire(request).await.expect("acquire");
            acquire.push(started.elapsed());
            let (d, _) = timed(env.as_ref(), &["true"]).await;
            truth.push(d);
            let (d, ran) = timed(
                env.as_ref(),
                &[
                    "sh",
                    "-c",
                    "i=0; while [ $i -lt 2000 ]; do i=$((i+1)); done; echo $i",
                ],
            )
            .await;
            assert_eq!(ran.stdout, b"2000\n");
            script.push(d);
            let started = Instant::now();
            env.release().await.expect("release");
            release.push(started.elapsed());
        }
        stats("acquire", acquire);
        stats("exec true", truth);
        stats("exec small script", script);
        stats("release", release);
    }
}
