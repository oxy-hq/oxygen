use serde_json::json;

use super::*;

const ZONE: &str = "s3://oxy-dev-source-uploads/7067a766-a618-4aad-9104-46b24f35a47a";

fn scope(extra: &[&str]) -> AmbientReadScope {
    let extra: Vec<String> = extra.iter().map(|s| s.to_string()).collect();
    AmbientReadScope::from_parts(Some(ZONE), &extra).expect("valid scope")
}

fn admits(scope: &AmbientReadScope, kind: &str, path: &str) -> bool {
    scope.admit_path(kind, path).is_ok()
}

#[test]
fn the_workspace_zone_and_below_it_are_admitted() {
    let s = scope(&[]);
    for kind in AMBIENT_PATH_KINDS {
        assert!(admits(&s, kind, ZONE), "{kind}: the zone itself");
        assert!(
            admits(&s, kind, &format!("{ZONE}/")),
            "{kind}: trailing slash"
        );
        assert!(
            admits(&s, kind, &format!("{ZONE}/ubereats/pipelines__ue")),
            "{kind}: a derived base path"
        );
    }
}

#[test]
fn another_workspace_or_bucket_is_refused() {
    let s = scope(&[]);
    for path in [
        "s3://oxy-dev-source-uploads/00000000-0000-0000-0000-000000000000/ubereats/x",
        "s3://oxy-dev-source-uploads",
        "s3://oxy-dev-customer-apps/7067a766-a618-4aad-9104-46b24f35a47a",
        "gs://oxy-dev-source-uploads/7067a766-a618-4aad-9104-46b24f35a47a",
        "az://oxy-dev-source-uploads/7067a766-a618-4aad-9104-46b24f35a47a",
    ] {
        assert!(!admits(&s, "filesystem", path), "{path}");
    }
}

/// `ws1` must not admit `ws10`: the engine lists with a delimiter, so the
/// match must be by whole segment too.
#[test]
fn prefixes_match_whole_segments() {
    let s = AmbientReadScope::from_parts(Some("s3://b/ws1"), &["/data/ue".into()]).unwrap();
    assert!(admits(&s, "filesystem", "s3://b/ws1/x"));
    assert!(!admits(&s, "filesystem", "s3://b/ws10"));
    assert!(!admits(&s, "filesystem", "s3://b/ws10/x"));
    assert!(!admits(&s, "filesystem", "s3://b/ws"));
    assert!(admits(&s, "filesystem", "/data/ue/2026"));
    assert!(!admits(&s, "filesystem", "/data/uebereats"));
    assert!(!admits(&s, "filesystem", "/data"));
}

#[test]
fn dot_segments_and_duplicate_slashes_normalise_like_the_url_parser() {
    let s = scope(&[]);
    // `..` pops, so a path that climbs out of the zone is outside it.
    assert!(!admits(
        &s,
        "filesystem",
        &format!("{ZONE}/../00000000-0000-0000-0000-000000000000")
    ));
    assert!(!admits(&s, "filesystem", &format!("{ZONE}/x/../../..")));
    // A path that climbs and comes back is inside.
    assert!(admits(&s, "filesystem", &format!("{ZONE}/x/../y")));
    assert!(admits(&s, "filesystem", &format!("{ZONE}//./ubereats//p")));
    // Trailing spaces are stripped by the URL parser before `..` resolves.
    assert!(!admits(&s, "filesystem", &format!("{ZONE}/.. ")));
}

#[test]
fn characters_the_url_parser_reinterprets_are_refused() {
    let s = scope(&[]);
    for tail in [
        "/%2e%2e/x",
        "/a?b",
        "/a#/../..",
        "/a\\..",
        "/a\t/..",
        "/a\n",
    ] {
        assert!(
            !admits(&s, "filesystem", &format!("{ZONE}{tail}")),
            "{tail:?}"
        );
    }
}

/// The engine picks a backend by a case-sensitive prefix, so `S3://` is a
/// relative local path to it, and is refused as one.
#[test]
fn scheme_case_follows_the_engine() {
    let s = scope(&[]);
    let upper = ZONE.replacen("s3://", "S3://", 1);
    let err = s.admit_path("filesystem", &upper).unwrap_err().to_string();
    assert!(err.contains("absolute"), "{err}");
}

/// `s3a://` is the same S3 backend, so the zone covers it.
#[test]
fn s3a_is_the_same_backend_as_s3() {
    let s = scope(&[]);
    let s3a = ZONE.replacen("s3://", "s3a://", 1);
    assert!(admits(&s, "ubereats", &format!("{s3a}/ubereats/p")));
    assert!(!admits(&s, "ubereats", "s3a://oxy-dev-customer-apps/x"));
}

#[test]
fn local_paths_are_refused_unless_an_operator_allows_them() {
    let none = scope(&[]);
    for path in [
        "/proc/self/environ",
        "/var/run/secrets/kubernetes.io",
        "/data/ue",
        "/",
    ] {
        assert!(!admits(&none, "filesystem", path), "{path}");
        assert!(!admits(&none, "ubereats", path), "{path}");
    }
    let dev = scope(&["/data"]);
    assert!(admits(&dev, "filesystem", "/data/ue"));
    assert!(admits(&dev, "ubereats", "/data//./ue/"));
    assert!(!admits(&dev, "filesystem", "/proc/self"));
}

#[test]
fn relative_and_traversing_local_paths_are_refused_even_under_a_prefix() {
    let dev = scope(&["/data"]);
    for path in [
        "data/ue",
        "./data",
        "",
        " /data/ue",
        "/data/../proc/self",
        "/data/ue/..",
    ] {
        assert!(!admits(&dev, "filesystem", path), "{path:?}");
    }
}

#[test]
fn sftp_is_not_ambient_for_the_filesystem_source_only() {
    let s = AmbientReadScope::default();
    assert!(admits(&s, "filesystem", "sftp://sftp.example.com:22/drop"));
    assert!(admits(&s, "filesystem", "SFTP://sftp.example.com/drop"));
    // ubereats has no sftp reader: the engine would read a relative path.
    assert!(!admits(&s, "ubereats", "sftp://sftp.example.com/drop"));
}

/// No zone and no prefix: every ambient path is refused, and the error names
/// both settings so an operator knows what to set.
#[test]
fn nothing_configured_refuses_everything_and_says_why() {
    let s = AmbientReadScope::default();
    let err = s
        .admit_path("filesystem", "s3://bucket/key")
        .unwrap_err()
        .to_string();
    assert!(err.contains("OXY_SOURCE_UPLOAD_ZONE"), "{err}");
    assert!(err.contains(PREFIXES_VAR), "{err}");
    assert!(err.contains("server's own credentials"), "{err}");
    assert!(
        err.contains("s3://bucket/key"),
        "names the refused path: {err}"
    );
}

/// The operator's prefixes are not echoed to a pipeline author.
#[test]
fn the_error_does_not_list_the_operators_prefixes() {
    let s = scope(&["s3://legacy-vouched-bucket"]);
    let err = s
        .admit_path("filesystem", "s3://other/x")
        .unwrap_err()
        .to_string();
    assert!(!err.contains("legacy-vouched-bucket"), "{err}");
    assert!(err.contains(ZONE), "its own zone is named: {err}");
}

#[test]
fn only_ambient_kinds_are_checked() {
    let s = AmbientReadScope::default();
    let source = SourceConfig {
        kind: "rest_api".into(),
        config: json!({ "base_path": "/proc/self/environ" }),
    };
    assert!(s.admit(&source).is_ok());
    for kind in AMBIENT_PATH_KINDS {
        let source = SourceConfig {
            kind: kind.to_string(),
            config: json!({ "base_path": "/proc/self/environ" }),
        };
        assert!(s.admit(&source).is_err(), "{kind}");
    }
}

#[test]
fn unusable_operator_prefixes_are_refused() {
    for bad in [
        "/",
        "relative/dir",
        "/data/../etc",
        "sftp://h/d",
        "s3://",
        "s3://b/%2e",
    ] {
        assert!(
            AmbientReadScope::from_parts(None, &[bad.to_string()]).is_err(),
            "{bad}"
        );
    }
    // A bucket-only prefix vouches for the whole bucket, deliberately.
    let s = AmbientReadScope::from_parts(None, &["s3://legacy".into()]).unwrap();
    assert!(admits(&s, "filesystem", "s3://legacy/any/key"));
    // Blank entries (a trailing comma) are skipped, not refused.
    assert!(AmbientReadScope::from_parts(None, &[" ".into()]).is_ok());
}

/// The chokepoint: the public factory admits the ambient read before it
/// builds, so another workspace's zone, another bucket and the pod's own
/// filesystem never become a connector, while the run's own zone and an
/// operator prefix do.
#[tokio::test]
async fn the_factory_refuses_ambient_reads_outside_the_scope() {
    const ZONE: &str = "s3://oxy-dev-source-uploads/7067a766-a618-4aad-9104-46b24f35a47a";
    let access = crate::SourceAccess {
        reads: AmbientReadScope::from_parts(Some(ZONE), &["/data/dev".into()]).unwrap(),
        ..Default::default()
    };
    let built = async |kind: &str, base_path: &str| {
        let mut config = json!({ "base_path": base_path });
        if kind == "filesystem" {
            config["pattern"] = json!("*.csv");
            config["format"] = json!("csv");
        }
        crate::build_source_connector(
            &SourceConfig {
                kind: kind.to_string(),
                config,
            },
            None,
            airway::connector::Environment::Production,
            &access,
        )
        .await
        .map(|_| ())
    };
    for kind in ["filesystem", "ubereats"] {
        for refused in [
            "s3://oxy-dev-source-uploads/00000000-0000-0000-0000-000000000000/ubereats/p",
            "s3://oxy-dev-customer-apps/some-app",
            "/proc/self",
        ] {
            let err = built(kind, refused).await.expect_err(refused).to_string();
            assert!(
                err.contains("server's own credentials"),
                "{kind} {refused}: {err}"
            );
        }
        built(kind, &format!("{ZONE}/ubereats/pipelines__ue"))
            .await
            .expect("the derived zone");
        built(kind, "/data/dev/ue")
            .await
            .expect("an operator prefix");
    }
    // A kind that reads no ambient path builds whatever its config says (a
    // public address, so egress admission resolves nothing).
    crate::build_source_connector(
        &SourceConfig {
            kind: "rest_api".into(),
            config: json!({ "base_url": "https://93.184.216.34", "endpoints": [] }),
        },
        None,
        airway::connector::Environment::Production,
        &crate::SourceAccess::default(),
    )
    .await
    .map(|_| ())
    .unwrap_or_else(|e| assert!(!e.to_string().contains("server's own credentials"), "{e}"));
}

/// "Not set" is said only when it is not set: a configured zone that cannot
/// be used is named with its reason, or an operator is sent to a manifest
/// where they find the variable present and are stuck.
#[test]
fn an_unset_zone_and_an_unusable_one_are_told_apart() {
    let refusal = |zone: Result<(String, Location), String>| {
        AmbientReadScope {
            zone,
            extra: Vec::new(),
        }
        .admit_path("filesystem", "s3://bucket/key")
        .unwrap_err()
        .to_string()
    };

    let unset = refusal(zone_from(Err(ZoneError::NotConfigured)));
    assert!(
        unset.contains("OXY_SOURCE_UPLOAD_ZONE is not set"),
        "{unset}"
    );
    let default = AmbientReadScope::default()
        .admit_path("filesystem", "s3://bucket/key")
        .unwrap_err()
        .to_string();
    assert_eq!(default, unset, "the default scope is the unset one");

    for (malformed, names) in [
        (Err(ZoneError::NotS3Url("gs://b".into())), "gs://b"),
        (Err(ZoneError::NoBucket), "names no bucket"),
        (
            Ok("s3://bkt%20/7067a766".to_string()),
            "s3://bkt%20/7067a766",
        ),
    ] {
        let said = refusal(zone_from(malformed));
        assert!(!said.contains("is not set"), "set but unusable: {said}");
        assert!(said.contains(names), "names the value or its fault: {said}");
        assert!(said.contains("OXY_SOURCE_UPLOAD_ZONE"), "{said}");
    }
}
