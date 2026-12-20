use super::*;

#[test]
fn a_bare_pool_gets_the_shipped_template() {
    let p = parse_profiles("probe=oxy-runner-isolated").unwrap();
    let probe = &p["probe"];
    assert_eq!(probe.warm_pool, "oxy-runner-isolated");
    assert_eq!(probe.network, Network::None);
    assert_eq!(
        probe.resources,
        Resources {
            cpu_millis: 1000,
            memory_mib: 1024,
            scratch_mib: 256
        }
    );
    assert_eq!(probe.scratch_dir.as_deref(), Some("/scratch"));
}

#[test]
fn a_full_entry_sets_every_field() {
    let p = parse_profiles("a=pool-a, airway=pool-b:2000:4096:0:public").unwrap();
    assert_eq!(p.len(), 2);
    let airway = &p["airway"];
    assert_eq!(airway.network, Network::PublicOnly);
    assert_eq!(airway.resources.cpu_millis, 2000);
    assert_eq!(airway.resources.memory_mib, 4096);
    assert_eq!(airway.scratch_dir, None);
}

#[test]
fn a_model_proxy_network_is_one_platform_endpoint() {
    let p = parse_profiles("agent=pool-c:1000:1024:256:model-proxy").unwrap();
    assert_eq!(
        p["agent"].network,
        Network::Platform(vec![PlatformEndpoint::ModelProxy])
    );
}

#[test]
fn public_airhouse_is_public_plus_exactly_the_airhouse_endpoint() {
    let p = parse_profiles("airway=pool-d:1000:1024:256:public+airhouse").unwrap();
    assert_eq!(
        p["airway"].network,
        Network::PublicAnd(vec![PlatformEndpoint::Airhouse])
    );
    for bad in [
        "public+",
        "public+model-proxy",
        "airhouse",
        "public+airhouse+x",
    ] {
        assert!(
            parse_profiles(&format!("a=p:1:2:3:{bad}")).is_err(),
            "{bad:?}"
        );
    }
}

#[test]
fn malformed_input_is_refused_with_the_entry() {
    for bad in [
        "",
        "probe",
        "probe=",
        "=pool",
        "Probe=pool",
        "probe=Pool",
        "probe=a:1:2",
        "probe=a:x:2:3:none",
        "probe=a:1:2:3:lan",
        "probe=a,probe=b",
        "-x=pool",
        "p=a:1:2:3:none:9",
    ] {
        assert!(parse_profiles(bad).is_err(), "{bad:?} must be refused");
    }
    let err = parse_profiles("probe=a:1:2:3:lan").unwrap_err();
    assert!(err.to_string().contains("probe=a:1:2:3:lan"), "{err}");
}

#[test]
fn both_variables_are_required() {
    assert_eq!(
        KubeConfig::from_values(None, Some("p=a")).unwrap_err(),
        ConfigError::Missing(NAMESPACE_VAR)
    );
    assert_eq!(
        KubeConfig::from_values(Some("ns"), Some("  ")).unwrap_err(),
        ConfigError::Missing(PROFILES_VAR)
    );
    let c = KubeConfig::from_values(Some("ns"), Some("p=a")).unwrap();
    assert_eq!(c.namespace, "ns");
    assert_eq!(c.claim_wait, Duration::from_secs(60));
    assert_eq!(c.container, "runner");
}

#[test]
fn the_per_org_cap_is_off_unless_set_and_must_be_positive() {
    let base = || KubeConfig::new("ns", HashMap::new());

    assert_eq!(base().with_per_org_cap(None).unwrap().per_org_cap, None);
    assert_eq!(
        base().with_per_org_cap(Some("  ")).unwrap().per_org_cap,
        None
    );
    assert_eq!(
        base().with_per_org_cap(Some("4")).unwrap().per_org_cap,
        Some(4)
    );
    for bad in ["0", "-1", "four"] {
        assert_eq!(
            base().with_per_org_cap(Some(bad)).unwrap_err(),
            ConfigError::PerOrgCap(bad.to_string())
        );
    }
}
