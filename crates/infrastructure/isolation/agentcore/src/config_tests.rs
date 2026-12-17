use super::*;

#[test]
fn a_profile_names_its_mode_and_is_granted_no_network() {
    let p = parse_profiles(
        "probe=oxy_isolation_trial_sandbox-uQZTi5oHT1:sandbox, \
         web=aws.codeinterpreter.v1:public",
    )
    .unwrap();
    assert_eq!(p["probe"].mode, Mode::Sandbox);
    assert_eq!(p["probe"].network, None);
    assert_eq!(
        p["probe"].interpreter,
        "oxy_isolation_trial_sandbox-uQZTi5oHT1"
    );
    assert_eq!(p["web"].mode, Mode::Public);
    assert_eq!(p["web"].network, None);
    assert_eq!(p["probe"].resources.cpu_millis, 2000);
}

#[test]
fn a_bare_interpreter_or_an_unknown_mode_is_refused() {
    for bad in [
        "probe=oxy_x-abc",
        "probe=oxy_x-abc:none",
        "probe=oxy_x-abc:vpc",
        "probe=oxy_x-abc:none-accept-aws-egress",
        "probe=oxy_x-abc:public-accept-metadata",
        "probe=:sandbox",
        "probe=arn:aws:bedrock-agentcore:us-west-2:1:code-interpreter-custom/x:sandbox",
        "Probe=x:sandbox",
        "=x:sandbox",
        "",
    ] {
        assert!(parse_profiles(bad).is_err(), "{bad:?} must be refused");
    }
}

#[test]
fn a_profile_listed_twice_is_refused() {
    let twice = "a=x-1:sandbox,a=x-2:sandbox";
    assert!(parse_profiles(twice).is_err());
}

#[test]
fn from_values_needs_profiles_and_trims_the_region() {
    assert_eq!(
        AgentCoreConfig::from_values(None, None).unwrap_err(),
        ConfigError::Missing(PROFILES_VAR)
    );
    let c = AgentCoreConfig::from_values(Some(" us-west-2 "), Some("a=x-1:sandbox")).unwrap();
    assert_eq!(c.region.as_deref(), Some("us-west-2"));
    let blank = AgentCoreConfig::from_values(Some(" "), Some("a=x-1:sandbox")).unwrap();
    assert_eq!(blank.region, None);
}
