//! The submit rules over a parsed spec (moved with [`super::plan`] from
//! `oxy-api-previews`' `sample::tests`). How a refusal answers over HTTP is
//! the surface's, and tested there.

use chrono::Utc;
use serde_json::json;

use super::SampleRefusal;
use super::plan::{Asked, PlannedSample, plan};
use crate::config::AirwayPipelineSpec;
use crate::schema_compat::Schema;

fn spec(kind: &str, config: &str, destination: &str) -> AirwayPipelineSpec {
    let yaml = format!(
        "name: p\nsource:\n  kind: {kind}\n  config:\n{config}\ndestination:\n{destination}\n"
    );
    AirwayPipelineSpec::from_yaml_str(&yaml).expect("the fixture parses")
}

fn ask(
    spec: &AirwayPipelineSpec,
    resources: &[String],
    has_sandbox: bool,
) -> Result<PlannedSample, SampleRefusal> {
    let asked = Asked {
        window: None,
        resources,
        has_sandbox,
    };
    plan(spec, &asked, None, Utc::now())
}

const AIRHOUSE: &str = "  database: airhouse\n  dataset_name: raw_p";

fn rest_api(endpoints: &[&str]) -> AirwayPipelineSpec {
    let mut config = "    base_url: https://example.test\n    endpoints:\n".to_string();
    for e in endpoints {
        config.push_str(&format!("      - name: {e}\n        path: /{e}\n"));
    }
    spec("rest_api", config.trim_end(), AIRHOUSE)
}

#[test]
fn cdc_and_sp_api_are_refused() {
    let config = "    connection_string: postgres://x/y";
    for kind in ["postgres_cdc", "pgoutput", "sp_api"] {
        let s = spec(kind, config, AIRHOUSE);
        let refusal = ask(&s, &["orders".into()], false).unwrap_err();
        assert_eq!(refusal.code(), "sample_refused", "{kind}");
    }
}

#[test]
fn non_windowed_needs_resources() {
    let two = rest_api(&["orders", "customers"]);
    let err = ask(&two, &[], false).unwrap_err();
    assert_eq!(err.code(), "resources_required", "{err}");
    assert!(
        err.to_string().contains("orders"),
        "names what it advertises: {err}"
    );

    let named = ask(&two, &["orders".into()], false).unwrap();
    assert_eq!(named.resources, vec!["orders".to_string()]);
    assert!(named.wall_clock_capped, "no window bounds it");
    assert_eq!(named.dataset_name.as_deref(), Some("raw_p"));
    assert_eq!(named.window, None);

    let one = rest_api(&["orders"]);
    assert!(
        ask(&one, &[], false).is_ok(),
        "a single resource needs no naming"
    );
    let unknown = ask(&two, &["refunds".into()], false).unwrap_err();
    assert_eq!(unknown.code(), "unknown_resource");
}

#[test]
fn a_rotate_on_use_source_needs_its_sandbox_and_a_window_source_gets_a_week() {
    let qb = spec(
        "quickbooks",
        "    client_id: c\n    refresh_token_var: QB_R\n    client_secret_var: QB_S\n    realm_id: \"1\"",
        AIRHOUSE,
    );
    let err = ask(&qb, &[], false).unwrap_err();
    assert_eq!(err.code(), "sandbox_required");
    let ok = ask(&qb, &[], true).unwrap();
    let window = ok.window.expect("windowed");
    assert_eq!(window.to - window.from, chrono::Duration::days(7));
    assert!(!ok.wall_clock_capped);
}

#[test]
fn an_inline_destination_other_than_memory_is_refused() {
    let inline = "  kind: postgres\n  config:\n    connection_string: postgres://prod/db\n    dataset_name: raw";
    let s = spec(
        "rest_api",
        "    base_url: https://x.test\n    endpoints:\n      - name: a\n        path: /a",
        inline,
    );
    let err = ask(&s, &[], false).unwrap_err();
    assert_eq!(err.code(), "sample_refused", "{err}");
}

/// SHOULD-FIX 4: a table whose load writes airway's metadata into `main` — a
/// `replacing` resource, or one production holds as `replacing` or with a
/// watermark column — is refused at submit (`422 sample_unsupported`); a
/// sample of the pipeline's other resources is not.
#[test]
fn a_replacing_or_watermarked_table_is_unsupported() {
    let config = "    base_url: https://example.test\n    endpoints:\n      - name: orders\n        path: /orders\n        write_disposition: replacing\n        primary_key: [id]\n      - name: customers\n        path: /customers";
    let s = spec("rest_api", config, AIRHOUSE);
    let err = ask(&s, &["orders".into()], false).unwrap_err();
    assert_eq!(err.code(), "sample_unsupported", "{err}");
    assert!(err.to_string().contains("`main`"), "{err}");
    assert!(err.to_string().contains("orders"), "{err}");
    assert!(
        ask(&s, &["customers".into()], false).is_ok(),
        "the other resource samples"
    );

    let stored: Schema = serde_json::from_value(json!({
        "name": "p", "version": 1, "version_hash": "", "engine_version": 1,
        "tables": { "customers": { "name": "customers", "columns": {},
                                   "write_disposition": "merge", "business_column": "day" } }
    }))
    .unwrap();
    let asked = Asked {
        window: None,
        resources: &["customers".into()],
        has_sandbox: false,
    };
    let err = plan(&s, &asked, Some(&stored), Utc::now()).unwrap_err();
    assert_eq!(
        err.code(),
        "sample_unsupported",
        "a watermark column production holds"
    );
}
