use std::time::Duration;

use crate::files::{check_path, parse_listing};
use crate::{
    AcquireRequest, Capabilities, Command, FileEntry, Grant, Isolation, IsolationError, Level,
    MAX_TTL, Network, Owner, Profile, Refused, Resources, UnconfiguredIsolation,
};

fn request() -> AcquireRequest {
    AcquireRequest {
        profile: Profile::new(Profile::PROBE),
        resources: Resources {
            cpu_millis: 500,
            memory_mib: 512,
            scratch_mib: 64,
        },
        network: Network::None,
        ttl: Duration::from_secs(600),
        owner: Owner::Platform,
        min_level: Level::MicroVm,
        purpose: "test".to_string(),
        idle_timeout: None,
        needs: Capabilities::NONE,
    }
}

fn grant_for(r: &AcquireRequest) -> Grant {
    Grant {
        level: Level::MicroVm,
        network: r.network.clone(),
        network_enforced: true,
        resources: r.resources,
        resources_enforced: true,
        ttl: r.ttl,
        idle_timeout: r.idle_timeout,
        capabilities: r.needs,
        scratch_dir: Some("/scratch".to_string()),
    }
}

#[test]
fn a_well_formed_request_validates() {
    assert_eq!(request().validate(), Ok(()));
}

#[test]
fn malformed_requests_are_refused_with_a_reason() {
    let cases: Vec<(&str, Box<dyn Fn(&mut AcquireRequest)>)> = vec![
        ("empty profile", Box::new(|r| r.profile = Profile::new(""))),
        (
            "upper-case profile",
            Box::new(|r| r.profile = Profile::new("Probe")),
        ),
        ("zero ttl", Box::new(|r| r.ttl = Duration::ZERO)),
        (
            "ttl past the max",
            Box::new(|r| r.ttl = MAX_TTL + Duration::from_secs(1)),
        ),
        ("zero cpu", Box::new(|r| r.resources.cpu_millis = 0)),
        ("zero memory", Box::new(|r| r.resources.memory_mib = 0)),
        (
            "empty allow-list",
            Box::new(|r| r.network = Network::AllowList(vec![])),
        ),
        (
            "wildcard host",
            Box::new(|r| r.network = Network::AllowList(vec!["*.example.com".into()])),
        ),
        (
            "host with a port",
            Box::new(|r| r.network = Network::AllowList(vec!["example.com:443".into()])),
        ),
        ("long purpose", Box::new(|r| r.purpose = "x".repeat(121))),
        (
            "empty platform network",
            Box::new(|r| r.network = Network::Platform(vec![])),
        ),
        (
            "empty public-and",
            Box::new(|r| r.network = Network::PublicAnd(vec![])),
        ),
        (
            "zero idle",
            Box::new(|r| r.idle_timeout = Some(Duration::ZERO)),
        ),
        (
            "idle past the ttl",
            Box::new(|r| r.idle_timeout = Some(r.ttl * 2)),
        ),
    ];
    for (name, mutate) in cases {
        let mut r = request();
        mutate(&mut r);
        let got = r.validate().err().map(|e| e.refusal());
        assert_eq!(
            got,
            Some(Some(Refused::Request)),
            "{name} should be refused"
        );
    }
}

#[test]
fn a_matching_grant_satisfies() {
    let r = request();
    assert_eq!(grant_for(&r).satisfies(&r), Ok(()));
}

#[test]
fn a_weaker_grant_never_satisfies() {
    let r = request();
    let cases: Vec<(&str, Box<dyn Fn(&mut Grant)>)> = vec![
        ("process level", Box::new(|g| g.level = Level::Process)),
        (
            "unenforced network at microvm",
            Box::new(|g| g.network_enforced = false),
        ),
        (
            "unenforced resources at microvm",
            Box::new(|g| g.resources_enforced = false),
        ),
        (
            "public network for none",
            Box::new(|g| g.network = Network::PublicOnly),
        ),
        ("less memory", Box::new(|g| g.resources.memory_mib = 256)),
        ("less cpu", Box::new(|g| g.resources.cpu_millis = 250)),
        ("longer ttl", Box::new(|g| g.ttl = Duration::from_secs(601))),
        (
            "much shorter ttl",
            Box::new(|g| g.ttl = Duration::from_secs(60)),
        ),
        ("no scratch dir", Box::new(|g| g.scratch_dir = None)),
    ];
    for (name, mutate) in cases {
        let mut g = grant_for(&r);
        mutate(&mut g);
        assert!(g.satisfies(&r).is_err(), "{name} should not satisfy");
    }
}

#[test]
fn a_stricter_network_does_not_honour_a_public_request() {
    // Exact, on purpose: an Airway run that gets no network fails as if the
    // source were down.
    assert!(!Network::None.honours(&Network::PublicOnly));
    assert!(!Network::PublicOnly.honours(&Network::None));
    let a = Network::AllowList(vec!["b.example.com".into(), "a.example.com".into()]);
    let b = Network::AllowList(vec!["a.example.com".into(), "b.example.com".into()]);
    assert!(a.honours(&b), "an allow-list is a set");
}

#[test]
fn public_and_is_honoured_only_by_exactly_those_endpoints() {
    use crate::PlatformEndpoint::{Airhouse, ModelProxy};
    let ask = Network::PublicAnd(vec![Airhouse]);
    assert!(ask.honours(&Network::PublicAnd(vec![Airhouse, Airhouse])));
    // Not by the public internet alone, not by the same endpoints without the
    // internet, not by a different or larger set, and not the reverse.
    assert!(!Network::PublicOnly.honours(&ask));
    assert!(!ask.honours(&Network::PublicOnly));
    assert!(!Network::Platform(vec![Airhouse]).honours(&ask));
    assert!(!ask.honours(&Network::Platform(vec![Airhouse])));
    assert!(!Network::PublicAnd(vec![ModelProxy]).honours(&ask));
    assert!(!Network::PublicAnd(vec![Airhouse, ModelProxy]).honours(&ask));
    assert!(!ask.honours(&Network::PublicAnd(vec![Airhouse, ModelProxy])));
    let both = Network::PublicAnd(vec![ModelProxy, Airhouse]);
    assert!(both.honours(&Network::PublicAnd(vec![Airhouse, ModelProxy])));
}

#[test]
fn a_process_grant_satisfies_a_process_request_with_advisory_network() {
    let mut r = request();
    r.min_level = Level::Process;
    let mut g = grant_for(&r);
    g.level = Level::Process;
    g.network_enforced = false;
    g.resources_enforced = false;
    assert_eq!(g.satisfies(&r), Ok(()));
}

#[test]
fn commands_are_validated() {
    let ok = Command::new(["sh", "-c", "true"], Duration::from_secs(1)).env("FOO_1", "bar");
    assert_eq!(ok.validate(), Ok(()));
    let t = Duration::from_secs(1);
    assert!(Command::new(Vec::<String>::new(), t).validate().is_err());
    assert!(Command::new([""], t).validate().is_err());
    assert!(Command::new(["a\0b"], t).validate().is_err());
    assert!(Command::new(["true"], Duration::ZERO).validate().is_err());
    assert!(Command::new(["true"], t).env("1X", "v").validate().is_err());
    assert!(
        Command::new(["true"], t)
            .env("A=B", "v")
            .validate()
            .is_err()
    );
}

#[test]
fn only_capacity_and_backend_errors_are_retryable() {
    assert!(IsolationError::Capacity("x".into()).retryable());
    assert!(IsolationError::Backend("x".into()).retryable());
    assert!(!IsolationError::NotConfigured.retryable());
    assert!(!IsolationError::refused(Refused::Network, "x").retryable());
    assert!(!IsolationError::NotFound("x".into()).retryable());
    assert!(!IsolationError::Gone("x".into()).retryable());
}

#[test]
fn the_unconfigured_port_refuses_every_acquire() {
    let port = UnconfiguredIsolation;
    let got = futures::executor::block_on(port.acquire(request()));
    assert!(matches!(got, Err(IsolationError::NotConfigured)));
    assert_eq!(port.backend().name, "unconfigured");
}

#[test]
fn a_grant_must_carry_the_idle_timeout_and_capabilities_asked_for() {
    let mut r = request();
    r.idle_timeout = Some(Duration::from_secs(60));
    r.needs.reattach = true;
    let g = grant_for(&r);
    assert_eq!(g.satisfies(&r), Ok(()));
    let mut no_idle = g.clone();
    no_idle.idle_timeout = None;
    assert!(no_idle.satisfies(&r).is_err());
    let mut no_reattach = g.clone();
    no_reattach.capabilities = Capabilities::NONE;
    assert!(no_reattach.satisfies(&r).is_err());
}

#[test]
fn capabilities_cover_only_what_they_have() {
    let all = Capabilities {
        stream_stdin: true,
        reattach: true,
        run_code: true,
    };
    assert_eq!(all.covers(&all), Ok(()));
    assert_eq!(Capabilities::NONE.covers(&Capabilities::NONE), Ok(()));
    let mut needs = Capabilities::NONE;
    needs.run_code = true;
    assert_eq!(Capabilities::NONE.covers(&needs), Err("run_code"));
}

#[test]
fn file_paths_stay_inside_scratch() {
    let g = grant_for(&request());
    assert_eq!(
        check_path(&g, "/scratch/out/a.csv"),
        Ok("/scratch/out/a.csv")
    );
    assert_eq!(g.output_dir().as_deref(), Some("/scratch/out"));
    for bad in [
        "/scratch",
        "/scratch/",
        "/scratchy/a",
        "/scratch/../etc/passwd",
        "/scratch/a/../../b",
        "relative/a",
        "/etc/passwd",
        "/scratch/a\0b",
    ] {
        let got = check_path(&g, bad).err().and_then(|e| e.refusal());
        assert_eq!(got, Some(Refused::Request), "{bad:?} must be refused");
    }
    let mut no_scratch = g;
    no_scratch.scratch_dir = None;
    assert!(check_path(&no_scratch, "/scratch/a").is_err());
}

#[test]
fn a_listing_parses_and_skips_garbage() {
    let out = b"f\t10\tb.csv\nd\t0\tcharts\nnot a line\nf\tx\tbad-size\nf\t3\t.hidden\n";
    let got = parse_listing(out);
    let want = [
        FileEntry {
            name: ".hidden".into(),
            size: 3,
            is_dir: false,
        },
        FileEntry {
            name: "b.csv".into(),
            size: 10,
            is_dir: false,
        },
        FileEntry {
            name: "charts".into(),
            size: 0,
            is_dir: true,
        },
    ];
    assert_eq!(got, want);
}
