use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Arc;

use serde_json::json;

use super::*;

/// A resolver the test controls: a name it does not know does not resolve.
struct Fake(HashMap<&'static str, Vec<&'static str>>);

#[async_trait]
impl HostResolver for Fake {
    async fn resolve(&self, host: &str, _port: u16) -> std::io::Result<Vec<IpAddr>> {
        self.0
            .get(host)
            .map(|ips| ips.iter().map(|ip| ip.parse().unwrap()).collect())
            .ok_or_else(|| std::io::Error::other("no such host"))
    }
}

fn fake() -> Arc<dyn HostResolver> {
    Arc::new(Fake(HashMap::from([
        ("api.example.com", vec!["93.184.216.34"]),
        ("rebind.example.com", vec!["127.0.0.1"]),
        ("split.example.com", vec!["93.184.216.34", "10.0.0.7"]),
        ("metadata.example.com", vec!["169.254.169.254"]),
        ("mapped.example.com", vec!["::ffff:169.254.170.23"]),
        ("peered.example.com", vec!["10.20.0.5"]),
        ("nine.example.com", vec!["10.9.9.9"]),
    ])))
}

fn scope(allowed: &[&str]) -> EgressScope {
    let allowed: Vec<String> = allowed.iter().map(|s| s.to_string()).collect();
    EgressScope::from_parts(&allowed, fake()).expect("valid allow list")
}

fn rest(base_url: &str) -> SourceConfig {
    SourceConfig {
        kind: "rest_api".into(),
        config: json!({"base_url": base_url, "endpoints": []}),
    }
}

async fn admits(scope: &EgressScope, base_url: &str) -> Result<(), String> {
    scope
        .admit(&rest(base_url))
        .await
        .map_err(|e| e.to_string())
}

#[tokio::test]
async fn a_public_host_is_admitted() {
    let s = scope(&[]);
    admits(&s, "https://api.example.com/v1").await.unwrap();
    admits(&s, "http://93.184.216.34:8080/").await.unwrap();
    admits(&s, "https://[2606:4700:4700::1111]/").await.unwrap();
}

#[tokio::test]
async fn literal_private_addresses_are_refused() {
    let s = scope(&[]);
    for url in [
        "http://169.254.169.254/latest/meta-data/",
        "http://169.254.170.23/v1/credentials",
        "http://127.0.0.1:9000/",
        "http://10.0.0.1/",
        "http://100.64.1.1/",
        "http://[::1]/",
        "http://[::ffff:169.254.169.254]/",
        "http://[fd00::1]/",
        // The URL parser reads these as 127.0.0.1, as the engine does.
        "http://2130706433/",
        "http://0x7f.1/",
    ] {
        let err = admits(&s, url).await.unwrap_err();
        assert!(err.contains("outside the public internet"), "{url}: {err}");
        assert!(
            err.contains(ALLOW_HOSTS_VAR),
            "{url}: names the setting: {err}"
        );
    }
}

#[tokio::test]
async fn internal_names_are_refused_before_resolving() {
    let s = scope(&[]);
    for url in [
        "http://localhost:8123/",
        "http://pg.default.svc.cluster.local:5432/",
        "http://kube-dns.kube-system.svc/",
        "http://metadata.google.internal/",
    ] {
        let err = admits(&s, url).await.unwrap_err();
        assert!(err.contains("internal name"), "{url}: {err}");
    }
}

#[tokio::test]
async fn a_name_resolving_inward_is_refused_without_naming_the_address() {
    let s = scope(&[]);
    for host in [
        "rebind.example.com",
        "split.example.com",
        "metadata.example.com",
        "mapped.example.com",
    ] {
        let err = admits(&s, &format!("https://{host}/")).await.unwrap_err();
        assert!(
            err.contains("resolves to an address outside"),
            "{host}: {err}"
        );
        assert!(
            !err.contains("169.254") && !err.contains("10.0.0.7"),
            "{err}"
        );
    }
}

#[tokio::test]
async fn a_name_that_does_not_resolve_is_refused() {
    let err = admits(&scope(&[]), "https://nowhere.example.com/")
        .await
        .unwrap_err();
    assert!(err.contains("does not resolve"), "{err}");
}

#[tokio::test]
async fn the_operator_list_admits_names_ports_and_ranges() {
    // By name, any port.
    admits(&scope(&["localhost"]), "http://localhost:8123/")
        .await
        .unwrap();
    // By name and port: only that port.
    let s = scope(&["peered.example.com:5432"]);
    let pg = |port: u16| SourceConfig {
        kind: "postgres_cdc".into(),
        config: json!({
            "connection_string": format!("postgres://u:p@peered.example.com:{port}/db"),
            "slot_name": "s", "publication_name": "p",
        }),
    };
    s.admit(&pg(5432)).await.unwrap();
    assert!(s.admit(&pg(5433)).await.is_err());
    // By range: a literal in it, and a name resolving into it.
    let s = scope(&["10.20.0.0/16", "127.0.0.1"]);
    admits(&s, "http://10.20.3.4/").await.unwrap();
    admits(&s, "https://peered.example.com/").await.unwrap();
    admits(&s, "http://127.0.0.1:41000/").await.unwrap();
    assert!(admits(&s, "http://10.21.0.1/").await.is_err());
    assert!(admits(&s, "http://127.0.0.2/").await.is_err());
    // A range does not open an internal name: list the name.
    assert!(admits(&s, "http://localhost/").await.is_err());
}

#[test]
fn unusable_list_entries_refuse_the_boot() {
    for bad in [
        "*.example.com",
        "0.0.0.0/0",
        "::/0",
        "10.0.0.0/33",
        "host:99999",
        "host:0",
        "10.0.0.5:0",
        "::ffff:10.0.0.0/104",
        "10.0.0.0/8:5432",
        "a b",
    ] {
        let err = EgressScope::from_parts(&[bad.to_string()], fake()).unwrap_err();
        assert!(err.contains(bad), "{bad}: names the entry: {err}");
    }
    let ok: Vec<String> = [
        "db.example.com",
        "db.example.com:5432",
        "[fd00::1]:5432",
        "  ",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    EgressScope::from_parts(&ok, fake()).expect("usable entries");
}

#[tokio::test]
async fn a_refusal_never_echoes_a_credential() {
    let s = scope(&[]);
    let source = SourceConfig {
        kind: "sql_database".into(),
        config: json!({
            "connection_string": "postgres://admin:hunter2@169.254.169.254:5432/db?sslmode=disable",
            "backend": "postgres",
        }),
    };
    let err = s.admit(&source).await.unwrap_err().to_string();
    assert!(err.contains("`169.254.169.254:5432`"), "{err}");
    assert!(!err.contains("hunter2") && !err.contains("admin"), "{err}");
    let err = s
        .admit_url(
            "google_sheets",
            "token_uri",
            "https://u:hunter2@[::1]/token",
        )
        .await
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("`[::1]:443`") && !err.contains("hunter2"),
        "{err}"
    );
}

#[tokio::test]
async fn a_kind_without_a_decision_is_refused() {
    let err = scope(&[])
        .admit(&SourceConfig {
            kind: "mongodb".into(),
            config: json!({}),
        })
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("no egress decision"), "{err}");
}

/// The factory admits before it builds: the run's connector never exists for
/// a host off the public internet.
#[tokio::test]
async fn the_factory_refuses_before_building() {
    let access = crate::SourceAccess {
        egress: scope(&[]),
        ..Default::default()
    };
    let err = crate::build_source_connector(
        &rest("http://169.254.169.254/latest"),
        None,
        airway::connector::Environment::Production,
        &access,
    )
    .await
    .map(|_| ())
    .unwrap_err()
    .to_string();
    assert!(
        err.contains("`169.254.169.254:80` (from `base_url`) refused"),
        "{err}"
    );
}

/// Every entry shape, as oxy parses it and as the engine reads oxy's
/// conversion: the engine's `Display` must give back exactly what oxy meant,
/// and where the engine can read the operator's raw spelling too, it must read
/// the same entry.
#[test]
fn every_entry_shape_converts_to_the_engine() {
    for (raw, engine) in [
        ("db.example.com", "db.example.com"),
        ("DB.Example.COM.", "db.example.com"),
        ("db.example.com:5432", "db.example.com:5432"),
        ("10.0.0.5", "10.0.0.5"),
        ("10.0.0.5:5432", "10.0.0.5:5432"),
        ("fd00::1", "fd00::1"),
        ("[fd00::1]", "fd00::1"),
        ("[fd00::1]:5432", "[fd00::1]:5432"),
        ("::ffff:10.0.0.5", "10.0.0.5"),
        ("[::ffff:10.0.0.5]:5432", "10.0.0.5:5432"),
        ("10.20.0.0/16", "10.20.0.0/16"),
        ("10.1.2.3/8", "10.1.2.3/8"),
        ("fd00::/8", "fd00::/8"),
        ("[fd00::]/8", "fd00::/8"),
        ("  10.0.0.5  ", "10.0.0.5"),
    ] {
        let converted = parse_allowed(raw)
            .and_then(|a| a.to_engine())
            .unwrap_or_else(|e| panic!("{raw}: {e}"));
        assert_eq!(converted.to_string(), engine, "{raw}");
        let direct = AllowHost::parse(raw).unwrap_or_else(|e| panic!("engine on {raw}: {e}"));
        assert_eq!(
            direct, converted,
            "{raw}: the engine reads the raw entry differently"
        );
    }
}

/// An entry the engine cannot use, or would read as something else, is an
/// error naming why, never dropped.
#[test]
fn an_entry_the_engine_reads_otherwise_is_refused() {
    let refused = |allowed: Allowed| allowed.to_engine().unwrap_err();
    let err = refused(Allowed::Name {
        name: "a/b".into(),
        port: None,
    });
    assert!(err.contains("Airway engine cannot use it"), "{err}");
    let err = refused(Allowed::Net {
        addr: "10.0.0.0".parse().unwrap(),
        prefix: 8,
        port: Some(5432),
    });
    assert!(err.contains("range cannot carry a port"), "{err}");
    // An IPv4-mapped address the parser did not fold: the engine folds it,
    // so it would hold a different entry from the one oxy checks.
    let err = refused(Allowed::Net {
        addr: "::ffff:10.0.0.5".parse().unwrap(),
        prefix: 128,
        port: None,
    });
    assert!(err.contains("reads it as `10.0.0.5`"), "{err}");
}

/// Admission and the engine's connect-time policy, over the same list: equal
/// on IP literals, and the engine never refuses at connect what admission
/// let through (it may let through what admission refused — a name with some
/// public addresses — which admission then stops).
#[tokio::test]
async fn admission_and_the_engine_agree_on_the_same_list() {
    let entries = [
        "10.20.0.0/16",
        "127.0.0.1",
        "10.9.9.9:5432",
        "peered.example.com:5432",
        "localhost",
        "fd00::/8",
    ];
    let s = scope(&entries);
    let engine = airway::egress::EgressPolicy::public_only(
        entries
            .iter()
            .map(|e| parse_allowed(e).unwrap().to_engine().unwrap())
            .collect(),
    );
    // (host, port, admitted, engine connects)
    let cases: &[(&str, u16, bool, bool)] = &[
        ("10.20.3.4", 80, true, true),
        ("10.21.0.1", 80, false, false),
        ("127.0.0.1", 41000, true, true),
        ("127.0.0.2", 80, false, false),
        ("10.9.9.9", 5432, true, true),
        ("10.9.9.9", 5433, false, false),
        ("93.184.216.34", 443, true, true),
        ("169.254.169.254", 80, false, false),
        ("[fd00::5]", 443, true, true),
        ("[::ffff:10.20.0.1]", 80, true, true),
        ("[::ffff:169.254.169.254]", 80, false, false),
        ("api.example.com", 443, true, true),
        ("rebind.example.com", 443, true, true),
        ("metadata.example.com", 80, false, false),
        ("mapped.example.com", 80, false, false),
        ("peered.example.com", 5432, true, true),
        // Listed only for 5432: the engine refuses another port, public or
        // not, so admission does too (its address is in a listed range).
        ("peered.example.com", 443, false, false),
        // Its address is listed only with a port, which a resolver cannot
        // honour: the engine refuses it, so admission does too.
        ("nine.example.com", 5432, false, false),
        ("localhost", 8123, true, true),
        ("split.example.com", 443, false, true),
    ];
    for &(host, port, admitted, connects) in cases {
        let target = Target::host("base_url", host, Some(port));
        let ours = s.judge(&target).await.is_none();
        let theirs = engine.check_host(host, Some(port)).is_ok()
            && match &target.endpoint {
                Endpoint::Name(name) => {
                    // `localhost` is listed by name, so the engine keeps
                    // whatever it resolves to; the fake does not know it.
                    let resolved = fake()
                        .resolve(name, port)
                        .await
                        .unwrap_or_default()
                        .into_iter()
                        .map(|ip| std::net::SocketAddr::new(ip, port))
                        .collect();
                    engine.filter_resolved(name, resolved).is_ok()
                }
                _ => true,
            };
        assert_eq!(ours, admitted, "admission of {host}:{port}");
        assert_eq!(theirs, connects, "engine on {host}:{port}");
        assert!(
            !ours || theirs,
            "{host}:{port}: admitted but the engine refuses"
        );
        if matches!(target.endpoint, Endpoint::Ip(_)) {
            assert_eq!(ours, theirs, "{host}:{port}: literals must agree");
        }
    }
}

/// The boot list reaches the engine in its own spelling. Touches the
/// process-wide list, so it relies on nextest's process per test.
#[test]
fn the_installed_list_reaches_the_engine() {
    let entries: Vec<String> = ["db.example.com:5432", "10.20.0.0/16", "::ffff:127.0.0.1"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    assert!(install_allowed_hosts(&entries).unwrap());
    let engine: Vec<String> = engine_allow_hosts()
        .unwrap()
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(engine, ["db.example.com:5432", "10.20.0.0/16", "127.0.0.1"]);
}

/// Reading the engine's list first seals the empty one, so admission cannot
/// later hold a list the installed engine policy does not.
#[test]
fn reading_the_engine_list_seals_it() {
    assert!(engine_allow_hosts().unwrap().is_empty());
    assert!(!install_allowed_hosts(&["10.0.0.1".to_string()]).unwrap());
    assert!(EgressScope::for_server().allowed.is_empty());
}
