use std::net::IpAddr;

use serde_json::{Value, json};

use super::*;

fn targets(kind: &str, config: Value) -> Vec<(String, Endpoint, Option<u16>)> {
    source_targets(&SourceConfig {
        kind: kind.into(),
        config,
    })
    .unwrap_or_else(|e| panic!("{kind}: {e}"))
    .into_iter()
    .map(|t| (t.field, t.endpoint, t.port))
    .collect()
}

fn name(n: &str) -> Endpoint {
    Endpoint::Name(n.into())
}

fn ip(s: &str) -> Endpoint {
    Endpoint::Ip(s.parse::<IpAddr>().unwrap())
}

fn t(field: &str, endpoint: Endpoint, port: u16) -> (String, Endpoint, Option<u16>) {
    (field.to_string(), endpoint, Some(port))
}

/// The factory's dispatch arms, read from its source: a kind wired there with
/// no decision in this file fails here, not in production.
#[test]
fn every_factory_kind_has_an_egress_decision() {
    let factory = include_str!("source_factory.rs");
    let body = factory
        .split("fn build_source_connector_inner(")
        .nth(1)
        .and_then(|rest| rest.split("\n}\n").next())
        .expect("the dispatch function");
    let mut wired: Vec<&str> = body
        .split('"')
        .collect::<Vec<_>>()
        .windows(3)
        .filter(|w| w[2].trim_start().starts_with("=> build_") || w[0].ends_with("kind == "))
        .map(|w| w[1])
        .collect();
    wired.sort_unstable();
    let mut decided = DECIDED_KINDS.to_vec();
    decided.sort_unstable();
    assert!(wired.len() >= 17, "the scan found every arm: {wired:?}");
    assert_eq!(wired, decided);
}

#[test]
fn rest_api_names_its_base_absolute_paths_and_token_url() {
    let got = targets(
        "rest_api",
        json!({
            "base_url": "https://api.example.com/v2",
            "auth": {"type": "o_auth2_client_credentials", "client_id": "c",
                     "client_secret": "s", "token_url": "https://login.example.com/token"},
            "endpoints": [
                {"name": "a", "path": "/users"},
                {"name": "b", "path": "http://169.254.169.254/latest"},
            ],
        }),
    );
    assert_eq!(
        got,
        vec![
            t("base_url", name("api.example.com"), 443),
            t("endpoints[1].path", ip("169.254.169.254"), 80),
            t("auth.token_url", name("login.example.com"), 443),
        ]
    );
}

#[test]
fn url_kinds_name_their_overrides_only() {
    let http_file = json!({"url": "http://[::ffff:10.0.0.1]:8080/f.csv", "format": "csv",
                           "resource_name": "f"});
    assert_eq!(
        targets("http_file", http_file),
        vec![t("url", ip("::ffff:10.0.0.1"), 8080)]
    );
    let toast = json!({"client_id": "c", "client_secret": "s", "restaurant_guids": ["g"]});
    assert!(
        targets("toast", toast.clone()).is_empty(),
        "default host is Toast's"
    );
    let mut custom = toast;
    custom["base_url"] = json!("http://LOCALHOST.:9999");
    assert_eq!(
        targets("toast", custom),
        vec![t("base_url", name("localhost"), 9999)]
    );
    let qb = json!({"client_id": "c", "realm_id": 1, "base_url": "https://qb.example.com"});
    assert_eq!(
        targets("quickbooks", qb),
        vec![t("base_url", name("qb.example.com"), 443)]
    );
    let weather = json!({"provider": "open_meteo", "locations": [],
                         "archive_url": "http://wx.svc/archive"});
    assert_eq!(
        targets("weather", weather),
        vec![t("archive_url", name("wx.svc"), 80)]
    );
}

#[test]
fn overture_and_google_sheets_name_a_host_only_when_one_replaces_the_vendors() {
    let overture = |base: Option<&str>| {
        let mut c = json!({"release": "2026-05-21.0", "bboxes": []});
        if let Some(b) = base {
            c["base_url"] = json!(b);
        }
        targets("overture", c)
    };
    assert!(overture(None).is_empty());
    assert!(overture(Some("s3://my-mirror/overture")).is_empty());
    let sheets = |id: &str| targets("google_sheets", json!({"spreadsheet_id": id}));
    assert!(sheets("1AbCdEf").is_empty());
    assert_eq!(
        sheets("http://169.254.169.254/x#"),
        vec![t("spreadsheet_id", ip("169.254.169.254"), 80)]
    );
}

/// The engine splices `release` and `base_url` into `read_parquet('…')`, so
/// only values that cannot end that string pass.
#[test]
fn overture_refuses_values_the_engine_would_splice_into_sql() {
    let overture = |release: &str, base: Option<&str>| {
        let mut c = json!({"release": release, "bboxes": []});
        if let Some(b) = base {
            c["base_url"] = json!(b);
        }
        source_targets(&SourceConfig {
            kind: "overture".into(),
            config: c,
        })
    };
    overture("2026-05-21.0", None).expect("a real release, the default bucket");
    overture("2025-12-17.10", Some("s3://my-mirror/overture")).expect("an s3 mirror");
    for release in [
        "2026-05-21.0') UNION SELECT * FROM read_text('/proc/self/environ') --",
        "2026-05-21",
        "2026-5-21.0",
        "2026-05-21.",
        "../2026-05-21.0",
        "",
    ] {
        let err = overture(release, None).unwrap_err();
        assert!(err.contains("`release`"), "{release}: {err}");
    }
    for base in [
        "s3://b/x') UNION SELECT 1 --",
        "s3://b/x\\'",
        "s3://b/x\n",
        "http://mirror.example.com/o",
        // The engine refuses it at extract under the egress policy.
        "https://mirror.example.com/o",
        "https://127.0.0.1/o",
        "/etc",
        "gs://b/o",
        "S3://b/o",
    ] {
        let err = overture("2026-05-21.0", Some(base)).unwrap_err();
        assert!(err.contains("`base_url`"), "{base}: {err}");
    }
}

/// An account id is spliced into a host name; one carrying `/` must not hide
/// where the URL really goes.
#[test]
fn netsuite_reads_the_host_the_engine_builds() {
    let ns = |account: &str| {
        targets(
            "netsuite",
            json!({"account_id": account, "client_id": "c", "certificate_id": "k"}),
        )
    };
    assert_eq!(
        ns("1234567_SB1"),
        vec![t(
            "account_id",
            name("1234567-sb1.suitetalk.api.netsuite.com"),
            443
        )]
    );
    assert_eq!(
        ns("169.254.169.254/#"),
        vec![t("account_id", ip("169.254.169.254"), 443)]
    );
}

#[test]
fn clickhouse_reads_the_url_the_engine_dials() {
    let ch = |host: &str, extra: Value| {
        let mut c = json!({"host": host, "database": "d"});
        c.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        targets("clickhouse", c)
    };
    assert_eq!(
        ch("ch.example.com", json!({})),
        vec![t("host", name("ch.example.com"), 8123)]
    );
    assert_eq!(
        ch("ch.example.com", json!({"port": 8443, "secure": true})),
        vec![t("host", name("ch.example.com"), 8443)]
    );
    assert_eq!(
        ch("169.254.169.254/#", json!({})),
        vec![t("host", ip("169.254.169.254"), 80)]
    );
    assert_eq!(ch("[::1]", json!({})), vec![t("host", ip("::1"), 8123)]);
}

#[test]
fn postgres_dsns_are_read_in_every_form() {
    let sql = |dsn: &str| {
        targets(
            "sql_database",
            json!({"connection_string": dsn, "backend": "postgres"}),
        )
    };
    let field = "connection_string";
    assert_eq!(
        sql("postgres://u:p@db.example.com/x"),
        vec![t(field, name("db.example.com"), 5432)]
    );
    assert_eq!(
        sql("postgresql://u:p@[::ffff:127.0.0.1]:6543/x"),
        vec![t(field, ip("::ffff:127.0.0.1"), 6543)]
    );
    // Several hosts, each with its port.
    assert_eq!(
        sql("postgres://a.example.com:1,b.example.com:2/x"),
        vec![
            t(field, name("a.example.com"), 1),
            t(field, name("b.example.com"), 2)
        ]
    );
    // A `?host=` is one more host to try, and `hostaddr` is what is dialled.
    assert_eq!(
        sql("postgres://u@ok.example.com/x?host=10.0.0.9"),
        vec![
            t(field, name("ok.example.com"), 5432),
            t(field, ip("10.0.0.9"), 5432)
        ]
    );
    assert_eq!(
        sql("host=db.example.com hostaddr=169.254.169.254 port=5433 user=u password=p"),
        vec![
            t(field, name("db.example.com"), 5433),
            t(field, ip("169.254.169.254"), 5433),
        ]
    );
    assert_eq!(
        sql("host=/var/run/postgresql user=u"),
        vec![(field.to_string(), Endpoint::UnixSocket, None)]
    );
    let err = source_targets(&SourceConfig {
        kind: "postgres_cdc".into(),
        config: json!({"connection_string": "postgres://u:hunter2@h:notaport/x",
                       "slot_name": "s", "publication_name": "p"}),
    })
    .unwrap_err();
    assert!(!err.contains("hunter2"), "{err}");
}

#[test]
fn other_sql_backends_name_a_url_host_or_none() {
    let sql = |dsn: &str, backend: &str| {
        targets(
            "sql_database",
            json!({"connection_string": dsn, "backend": backend}),
        )
    };
    assert_eq!(
        sql("mysql://u:p@10.1.1.1:3306/x", "mysql"),
        vec![t("connection_string", ip("10.1.1.1"), 3306)]
    );
    assert!(sql("/data/app.db", "sqlite").is_empty());
    assert!(sql("anything", "custom").is_empty());
}

#[test]
fn filesystem_names_an_sftp_host_only() {
    let fs = |base: &str| {
        targets(
            "filesystem",
            json!({"base_path": base, "pattern": "*.csv", "format": "csv"}),
        )
    };
    assert_eq!(
        fs("sftp://files.vendor.example:2222/drop"),
        vec![t("base_path", name("files.vendor.example"), 2222)]
    );
    assert_eq!(
        fs("SFTP://127.0.0.1/drop"),
        vec![t("base_path", ip("127.0.0.1"), 22)]
    );
    assert!(fs("s3://bucket/prefix").is_empty());
    assert!(fs("/data/ubereats").is_empty());
}

#[test]
fn fixed_vendor_kinds_name_nothing() {
    for kind in ["sp_api", "amazon_ads", "ubereats"] {
        assert!(targets(kind, json!({})).is_empty(), "{kind}");
    }
}
