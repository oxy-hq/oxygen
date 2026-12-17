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
