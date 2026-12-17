use std::collections::HashMap;
use std::time::Duration;

use oxy_isolation::{Network, PlatformEndpoint, Profile, Resources};
use uuid::Uuid;

use super::*;

fn config() -> KubeConfig {
    let mut profiles = HashMap::new();
    profiles.insert(
        "probe".to_string(),
        KubeProfile::default_for("oxy-runner-isolated"),
    );
    KubeConfig::new("oxy-dev-sandbox", profiles)
}

fn request(owner: Owner) -> AcquireRequest {
    AcquireRequest {
        profile: Profile::new("probe"),
        resources: Resources {
            cpu_millis: 1000,
            memory_mib: 1024,
            scratch_mib: 256,
        },
        network: Network::None,
        ttl: Duration::from_secs(600),
        owner,
        min_level: Level::MicroVm,
        purpose: "probe 1".to_string(),
        idle_timeout: None,
        needs: Capabilities::NONE,
    }
}

/// How long acquire waits for a pod, as the default config has it.
const WAIT: Duration = Duration::from_secs(60);

fn now() -> DateTime<Utc> {
    "2026-12-17T10:00:00Z".parse().unwrap()
}

fn manifest(owner: Owner) -> Value {
    let cfg = config();
    claim_manifest(
        "probe",
        &cfg.profiles["probe"],
        &request(owner),
        now(),
        WAIT,
    )
}

#[test]
fn platform_claim_is_exactly_this() {
    assert_eq!(
        manifest(Owner::Platform),
        json!({
            "apiVersion": "extensions.agents.x-k8s.io/v1beta1",
            "kind": "SandboxClaim",
            "metadata": {
                "generateName": "oxy-",
                "labels": { "oxy.tech/profile": "probe", "oxy.tech/owner": "platform" },
                "annotations": {
                    "oxy.tech/purpose": "probe 1",
                    "oxy.tech/expires-at": "2026-12-17T10:10:00Z",
                    "oxy.tech/ttl-seconds": "600",
                },
            },
            "spec": {
                "warmPoolRef": { "name": "oxy-runner-isolated" },
                "lifecycle": { "shutdownTime": "2026-12-17T10:10:00Z", "shutdownPolicy": "Delete" },
            },
        })
    );
}

#[test]
fn org_and_workspace_owners_are_labelled() {
    let (org, ws) = (Uuid::from_u128(1), Uuid::from_u128(2));
    let m = manifest(Owner::Org(org));
    assert_eq!(
        m["metadata"]["labels"]["oxy.tech/owner-org"],
        org.to_string()
    );
    assert!(
        m["metadata"]["labels"]
            .get("oxy.tech/owner-workspace")
            .is_none()
    );
    assert!(m["metadata"]["labels"].get("oxy.tech/owner").is_none());
    let m = manifest(Owner::Workspace { org, workspace: ws });
    assert_eq!(
        m["metadata"]["labels"]["oxy.tech/owner-org"],
        org.to_string()
    );
    assert_eq!(
        m["metadata"]["labels"]["oxy.tech/owner-workspace"],
        ws.to_string()
    );
}

#[test]
fn subsecond_ttl_rounds_down_and_the_grant_says_so() {
    let mut r = request(Owner::Platform);
    r.ttl = Duration::from_millis(600_900);
    let cfg = config();
    let m = claim_manifest("probe", &cfg.profiles["probe"], &r, now(), WAIT);
    assert_eq!(
        m["spec"]["lifecycle"]["shutdownTime"],
        "2026-12-17T10:10:00Z"
    );
    let g = grant_for(&cfg.profiles["probe"], &r);
    assert_eq!(g.ttl, Duration::from_secs(600));
    assert!(g.satisfies(&r).is_ok());
}

#[test]
fn the_grant_is_the_profile_and_enforced() {
    let cfg = config();
    let r = request(Owner::Platform);
    let g = grant_for(&cfg.profiles["probe"], &r);
    assert_eq!(g.level, Level::MicroVm);
    assert!(g.network_enforced && g.resources_enforced);
    assert_eq!(g.scratch_dir.as_deref(), Some("/scratch"));
    assert!(g.satisfies(&r).is_ok());
}

#[test]
fn requests_the_config_cannot_serve_are_refused_with_their_kind() {
    let cfg = config();
    assert!(check_request(&cfg, &request(Owner::Platform)).is_ok());
    let cases: Vec<(&str, Refused, Box<dyn Fn(&mut AcquireRequest)>)> = vec![
        (
            "malformed",
            Refused::Request,
            Box::new(|r| r.ttl = Duration::ZERO),
        ),
        (
            "unknown profile",
            Refused::Profile,
            Box::new(|r| r.profile = Profile::new("airway")),
        ),
        (
            "public network",
            Refused::Network,
            Box::new(|r| r.network = Network::PublicOnly),
        ),
        (
            "allow list",
            Refused::Network,
            Box::new(|r| r.network = Network::AllowList(vec!["a.example.com".into()])),
        ),
        (
            "platform network",
            Refused::Network,
            Box::new(|r| r.network = Network::Platform(vec![PlatformEndpoint::ModelProxy])),
        ),
        (
            "more cpu",
            Refused::Resources,
            Box::new(|r| r.resources.cpu_millis = 2000),
        ),
        (
            "more memory",
            Refused::Resources,
            Box::new(|r| r.resources.memory_mib = 4096),
        ),
        (
            "more scratch",
            Refused::Resources,
            Box::new(|r| r.resources.scratch_mib = 512),
        ),
        (
            "ttl under a second",
            Refused::Ttl,
            Box::new(|r| r.ttl = Duration::from_millis(500)),
        ),
        (
            "idle under a second",
            Refused::Ttl,
            Box::new(|r| r.idle_timeout = Some(Duration::from_millis(500))),
        ),
        (
            "run_code",
            Refused::Capability,
            Box::new(|r| r.needs.run_code = true),
        ),
    ];
    for (name, kind, mutate) in cases {
        let mut r = request(Owner::Platform);
        mutate(&mut r);
        assert_eq!(
            check_request(&cfg, &r).err().and_then(|e| e.refusal()),
            Some(kind),
            "{name}"
        );
    }
}

fn config_with(network: &str) -> KubeConfig {
    let profiles = crate::config::parse_profiles(&format!(
        "probe=oxy-runner-isolated,egress=oxy-runner-public:1000:1024:256:{network}"
    ))
    .unwrap();
    KubeConfig::new("oxy-dev-sandbox", profiles)
}

fn asking(profile: &str, network: Network) -> AcquireRequest {
    let mut r = request(Owner::Platform);
    r.profile = Profile::new(profile);
    r.network = network;
    r
}

#[test]
fn public_only_is_served_by_a_profile_whose_template_carries_the_firewall() {
    let cfg = config_with("public");
    let public = asking("egress", Network::PublicOnly);
    let profile = check_request(&cfg, &public).expect("a public profile serves PublicOnly");
    let g = grant_for(profile, &public);
    assert_eq!(g.network, Network::PublicOnly);
    assert!(g.network_enforced && g.satisfies(&public).is_ok());
    // It never serves a stricter or different intent, and the network-isolated
    // profile in the same config still refuses PublicOnly.
    for other in [
        Network::None,
        Network::AllowList(vec!["a.example.com".into()]),
        Network::Platform(vec![PlatformEndpoint::ModelProxy]),
        Network::PublicAnd(vec![PlatformEndpoint::Airhouse]),
    ] {
        assert_eq!(
            check_request(&cfg, &asking("egress", other.clone()))
                .err()
                .and_then(|e| e.refusal()),
            Some(Refused::Network),
            "{other:?}"
        );
    }
    assert_eq!(
        check_request(&cfg, &asking("probe", Network::PublicOnly))
            .err()
            .and_then(|e| e.refusal()),
        Some(Refused::Network)
    );
}

#[test]
fn the_model_proxy_is_served_only_by_a_profile_configured_for_it() {
    let proxy = Network::Platform(vec![PlatformEndpoint::ModelProxy]);
    let cfg = config_with("model-proxy");
    assert!(check_request(&cfg, &asking("egress", proxy.clone())).is_ok());
    assert_eq!(
        check_request(&cfg, &asking("egress", Network::PublicOnly))
            .err()
            .and_then(|e| e.refusal()),
        Some(Refused::Network)
    );
    assert_eq!(
        check_request(&config_with("public"), &asking("egress", proxy))
            .err()
            .and_then(|e| e.refusal()),
        Some(Refused::Network)
    );
}

#[test]
fn the_backends_own_capabilities_are_accepted() {
    let cfg = config();
    let mut r = request(Owner::Platform);
    r.needs = Capabilities {
        stream_stdin: true,
        reattach: true,
        run_code: false,
    };
    assert!(check_request(&cfg, &r).is_ok());
    let g = grant_for(&cfg.profiles["probe"], &r);
    assert!(g.capabilities.reattach && g.capabilities.stream_stdin && !g.capabilities.run_code);
    assert!(g.satisfies(&r).is_ok());
    // Without the need, the grant does not claim re-attach.
    assert!(
        !grant_for(&cfg.profiles["probe"], &request(Owner::Platform))
            .capabilities
            .reattach
    );
}

#[test]
fn the_reaper_is_the_idle_deadline_never_past_the_ttl() {
    let t0 = now();
    let at = |s: i64| t0 + chrono::Duration::seconds(s);
    let deadline = at(600);
    assert_eq!(shutdown_time(t0, deadline, None), deadline);
    assert_eq!(
        shutdown_time(t0, deadline, Some(Duration::from_secs(30))),
        at(30)
    );
    assert_eq!(
        shutdown_time(at(590), deadline, Some(Duration::from_secs(30))),
        deadline
    );
    // Equal to now + min(ttl, idle) at acquire.
    assert_eq!(
        shutdown_time(t0, deadline, Some(Duration::from_secs(900))),
        deadline
    );
}

#[test]
fn an_idle_claim_records_its_deadlines() {
    let cfg = config();
    let mut r = request(Owner::Platform);
    r.idle_timeout = Some(Duration::from_secs(30));
    let m = claim_manifest("probe", &cfg.profiles["probe"], &r, now(), WAIT);
    // The idle timeout counts from the end of the wait for a pod, so a claim
    // that waits all of it for an empty pool is not reaped before it binds.
    assert_eq!(
        m["spec"]["lifecycle"]["shutdownTime"],
        "2026-12-17T10:01:30Z"
    );
    let short = claim_manifest(
        "probe",
        &cfg.profiles["probe"],
        &r,
        now(),
        Duration::from_millis(1),
    );
    assert_eq!(
        short["spec"]["lifecycle"]["shutdownTime"], "2026-12-17T10:00:31Z",
        "a part second of wait counts as a whole one"
    );
    r.ttl = Duration::from_secs(45);
    let capped = claim_manifest("probe", &cfg.profiles["probe"], &r, now(), WAIT);
    assert_eq!(
        capped["spec"]["lifecycle"]["shutdownTime"], "2026-12-17T10:00:45Z",
        "never past the TTL deadline"
    );
    r.ttl = Duration::from_secs(600);
    assert_eq!(
        m["metadata"]["annotations"]["oxy.tech/expires-at"],
        "2026-12-17T10:10:00Z"
    );
    assert_eq!(m["metadata"]["annotations"]["oxy.tech/idle-seconds"], "30");
    assert!(
        manifest(Owner::Platform)["metadata"]["annotations"]
            .get("oxy.tech/idle-seconds")
            .is_none()
    );
    let g = grant_for(&cfg.profiles["probe"], &r);
    assert_eq!(g.idle_timeout, Some(Duration::from_secs(30)));
    assert!(g.satisfies(&r).is_ok());
}

#[test]
fn the_shutdown_patch_touches_only_the_reaper() {
    assert_eq!(
        shutdown_patch(now()),
        json!({"spec": {"lifecycle": {"shutdownTime": "2026-12-17T10:00:00Z"}}})
    );
}

type Map = BTreeMap<String, String>;

fn stored(m: &Value, field: &str) -> Map {
    serde_json::from_value(m["metadata"][field].clone()).unwrap()
}

fn attachable(m: &Value, owner: &Owner, at: DateTime<Utc>) -> Option<Attachable> {
    check_attachable(
        Some(&stored(m, "labels")),
        Some(&stored(m, "annotations")),
        owner,
        at,
    )
}

#[test]
fn only_the_exact_owner_may_attach() {
    let (org, other_org, ws, other_ws) = (
        Uuid::from_u128(1),
        Uuid::from_u128(3),
        Uuid::from_u128(2),
        Uuid::from_u128(4),
    );
    let owners = [
        Owner::Platform,
        Owner::Org(org),
        Owner::Org(other_org),
        Owner::Workspace { org, workspace: ws },
        Owner::Workspace {
            org,
            workspace: other_ws,
        },
        Owner::Workspace {
            org: other_org,
            workspace: ws,
        },
    ];
    for made_for in owners {
        let m = manifest(made_for);
        for asking in owners {
            let got = attachable(&m, &asking, now()).is_some();
            assert_eq!(
                got,
                made_for == asking,
                "made for {made_for:?}, asked by {asking:?}"
            );
        }
    }
}

#[test]
fn attach_reads_the_grant_back_and_refuses_the_expired_and_the_unlabelled() {
    let mut r = request(Owner::Platform);
    r.idle_timeout = Some(Duration::from_secs(30));
    let cfg = config();
    let m = claim_manifest("probe", &cfg.profiles["probe"], &r, now(), WAIT);
    let found = attachable(&m, &Owner::Platform, now()).expect("attachable");
    assert_eq!(found.profile, "probe");
    assert_eq!(
        (found.ttl, found.idle),
        (Duration::from_secs(600), Some(Duration::from_secs(30)))
    );
    let g = grant_for_attached(&cfg.profiles["probe"], &found);
    assert!(g.capabilities.reattach && g.satisfies(&r).is_ok());
    // Past the deadline, to the second.
    let deadline: DateTime<Utc> = "2026-12-17T10:10:00Z".parse().unwrap();
    assert!(
        attachable(
            &m,
            &Owner::Platform,
            deadline - chrono::Duration::seconds(1)
        )
        .is_some()
    );
    assert!(attachable(&m, &Owner::Platform, deadline).is_none());
    // Missing labels or annotations.
    assert!(
        check_attachable(
            None,
            Some(&stored(&m, "annotations")),
            &Owner::Platform,
            now()
        )
        .is_none()
    );
    assert!(check_attachable(Some(&stored(&m, "labels")), None, &Owner::Platform, now()).is_none());
    let mut no_profile = stored(&m, "labels");
    no_profile.remove("oxy.tech/profile");
    assert!(
        check_attachable(
            Some(&no_profile),
            Some(&stored(&m, "annotations")),
            &Owner::Platform,
            now()
        )
        .is_none()
    );
    let mut no_deadline = stored(&m, "annotations");
    no_deadline.remove("oxy.tech/expires-at");
    assert!(
        check_attachable(
            Some(&stored(&m, "labels")),
            Some(&no_deadline),
            &Owner::Platform,
            now()
        )
        .is_none()
    );
}

#[test]
fn claim_names_are_dns_names() {
    assert!(is_claim_name("oxy-abc12"));
    for bad in ["", "../x", "Oxy-1", "a/b", "-a", "a b", "a?b=c"] {
        assert!(!is_claim_name(bad), "{bad:?}");
    }
}

#[test]
fn claim_status_is_read() {
    let ready = json!({"status": {"conditions": [
        {"type": "Other", "status": "True"}, {"type": "Ready", "status": "True"}],
        "sandbox": {"name": "oxy-abc"}}});
    assert!(claim_ready(&ready));
    assert_eq!(sandbox_name(&ready), Some("oxy-abc"));
    let waiting = json!({"status": {"conditions": [{"type": "Ready", "status": "False"}]}});
    assert!(!claim_ready(&waiting));
    assert!(!claim_ready(&json!({})));
    assert_eq!(sandbox_name(&waiting), None);
}

#[test]
fn pod_name_prefers_the_annotation() {
    assert_eq!(pod_name("sb", Some("warm-pod")), "warm-pod");
    assert_eq!(pod_name("sb", Some("")), "sb");
    assert_eq!(pod_name("sb", None), "sb");
}

#[test]
fn public_and_airhouse_is_served_only_by_a_profile_configured_for_it() {
    let ask = Network::PublicAnd(vec![PlatformEndpoint::Airhouse]);
    let cfg = config_with("public+airhouse");
    let request = asking("egress", ask.clone());
    let profile = check_request(&cfg, &request).expect("a public+airhouse profile serves it");
    let g = grant_for(profile, &request);
    assert_eq!(g.network, ask);
    assert!(g.network_enforced && g.satisfies(&request).is_ok());
    // It serves nothing narrower, wider or different.
    for other in [
        Network::PublicOnly,
        Network::None,
        Network::Platform(vec![PlatformEndpoint::Airhouse]),
        Network::Platform(vec![PlatformEndpoint::ModelProxy]),
        Network::PublicAnd(vec![
            PlatformEndpoint::Airhouse,
            PlatformEndpoint::ModelProxy,
        ]),
    ] {
        assert_eq!(
            check_request(&cfg, &asking("egress", other.clone()))
                .err()
                .and_then(|e| e.refusal()),
            Some(Refused::Network),
            "{other:?}"
        );
    }
    // A plain public profile, and the network-isolated one, refuse it.
    for word in ["public", "model-proxy"] {
        assert_eq!(
            check_request(&config_with(word), &asking("egress", ask.clone()))
                .err()
                .and_then(|e| e.refusal()),
            Some(Refused::Network),
            "{word}"
        );
    }
    assert_eq!(
        check_request(&cfg, &asking("probe", ask))
            .err()
            .and_then(|e| e.refusal()),
        Some(Refused::Network)
    );
}
