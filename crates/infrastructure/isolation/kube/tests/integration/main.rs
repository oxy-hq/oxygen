//! One grouped integration binary. Every case runs against a live cluster, so
//! each is skipped (and says so) unless `OXY_ISOLATION_KUBE_TEST=1`.

mod contract {
    use std::sync::Arc;
    use std::time::Duration;

    use oxy_isolation::Profile;
    use oxy_isolation_contract::Harness;
    use oxy_isolation_kube::{KubeConfig, KubeIsolation};

    /// The live harness: the current kubeconfig context, the `probe` profile
    /// from `OXY_ISOLATION_NAMESPACE` / `OXY_ISOLATION_PROFILES`, and
    /// optionally the profile that grants `PublicOnly`.
    async fn build() -> Harness {
        // What `oxy-server`'s `main` does first: the workspace enables both
        // rustls providers, so the process must name one.
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let var = |name: &str| std::env::var(name).ok();
        let config = KubeConfig::from_values(
            var("OXY_ISOLATION_NAMESPACE").as_deref(),
            var("OXY_ISOLATION_PROFILES").as_deref(),
        )
        .expect("the isolation config env");
        let probe = config
            .profiles
            .get("probe")
            .expect("a probe profile")
            .clone();
        let client = kube::Client::try_default().await.expect("a kube client");
        Harness {
            isolation: Arc::new(KubeIsolation::new(client, config)),
            profile: Profile::new(Profile::PROBE),
            resources: probe.resources,
            network: probe.network,
            short_ttl: Some(Duration::from_secs(60)),
            // `OXY_ISOLATION_KUBE_PUBLIC_PROFILE` names a configured profile
            // whose template carries the guest firewall; without it the
            // `PublicOnly` case skips (the `probe` profile refuses it).
            public_profile: var("OXY_ISOLATION_KUBE_PUBLIC_PROFILE").map(Profile::new),
            // Comma-separated `host:port`s only the cluster can name (cluster
            // DNS, the kube API service), which `PublicOnly` must not reach.
            blocked_endpoints: var("OXY_ISOLATION_KUBE_BLOCKED")
                .map(|v| {
                    v.split(',')
                        .map(str::trim)
                        .filter(|e| !e.is_empty())
                        .map(String::from)
                        .collect()
                })
                .unwrap_or_default(),
            short_idle: Some(Duration::from_secs(30)),
            acquire_bar: Some(Duration::from_secs(1)),
            egress_probe: Some(
                [
                    "sh",
                    "-c",
                    "wget -q -T 5 -O /dev/null https://checkip.amazonaws.com",
                ]
                .map(String::from)
                .to_vec(),
            ),
        }
    }

    fn live_harness() -> Option<Harness> {
        if std::env::var("OXY_ISOLATION_KUBE_TEST").as_deref() != Ok("1") {
            return None;
        }
        // The macro builds the harness inside each (async) test, so block here.
        let rt = tokio::runtime::Handle::current();
        Some(tokio::task::block_in_place(|| rt.block_on(build())))
    }

    oxy_isolation_contract::contract_tests!(live_harness());
}
