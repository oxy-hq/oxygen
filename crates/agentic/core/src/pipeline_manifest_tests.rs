use serde_json::json;

use super::*;

fn parse(v: serde_json::Value) -> Result<BTreeMap<String, PipelineSpec>, PipelineProblem> {
    parse_pipelines(Some(&v))
}

fn check(v: serde_json::Value) -> Result<(), PipelineProblem> {
    check_pipelines(&parse(v)?)
}

fn code(v: serde_json::Value) -> &'static str {
    check(v).expect_err("refused").code
}

fn github() -> serde_json::Value {
    json!({
        "github": {
            "source": "pull-github",
            "destination": "airhouse",
            "schedule": "*/30 * * * *",
            "limits": { "recordsPerPage": 5000, "pageBytes": 8388608, "cursorBytes": 4096 },
            "concurrency": "pipeline",
            "resources": {
                "issues": {
                    "disposition": "merge",
                    "primaryKey": ["id"],
                    "mergeKey": null,
                    "versionColumn": "updated_at",
                    "businessColumn": "created_at",
                    "columns": { "id": { "dataType": "big_int" } }
                }
            }
        }
    })
}

#[test]
fn the_design_example_parses_and_passes() {
    let parsed = parse(github()).unwrap();
    let p = &parsed["github"];
    assert_eq!(p.source_function(), Some("pull-github"));
    assert_eq!(p.limits(), DEFAULT_LIMITS);
    let issues = &p.resources["issues"];
    assert_eq!(issues.disposition, Disposition::Merge);
    assert_eq!(issues.primary_key(), ["id".to_string()]);
    assert_eq!(issues.columns["id"].data_type.as_deref(), Some("big_int"));
    check_pipelines(&parsed).unwrap();
}

#[test]
fn no_block_is_no_pipelines() {
    assert!(parse_pipelines(None).unwrap().is_empty());
    assert!(
        parse_pipelines(Some(&serde_json::Value::Null))
            .unwrap()
            .is_empty()
    );
}

#[test]
fn an_unknown_key_refuses_the_block() {
    let mut v = github();
    v["github"]["retries"] = json!(3);
    assert_eq!(parse(v).unwrap_err().code, "pipelines_invalid");
    let mut v = github();
    v["github"]["resources"]["issues"]["scd2"] = json!(true);
    assert_eq!(parse(v).unwrap_err().code, "pipelines_invalid");
}

#[test]
fn scd2_is_not_a_disposition() {
    let mut v = github();
    v["github"]["resources"]["issues"]["disposition"] = json!("scd2");
    assert_eq!(parse(v).unwrap_err().code, "pipelines_invalid");
}

#[test]
fn resources_run_in_name_order_whatever_the_manifest_writes() {
    let v = json!({ "p": { "source": "f", "resources": {
        "zeta": { "disposition": "append" },
        "alpha": { "disposition": "append" },
        "mid": { "disposition": "append" }
    }}});
    let parsed = parse(v).unwrap();
    assert_eq!(parsed["p"].resource_order(), ["alpha", "mid", "zeta"]);
}

#[test]
fn limits_take_each_written_value_else_the_default() {
    let mut v = github();
    v["github"]["limits"] = json!({ "recordsPerPage": 25000 });
    let parsed = parse(v).unwrap();
    assert_eq!(
        parsed["github"].limits(),
        PageLimits {
            records_per_page: 25_000,
            ..DEFAULT_LIMITS
        }
    );
    check_pipelines(&parsed).unwrap();
}

#[test]
fn a_limit_above_the_ceiling_or_zero_is_refused() {
    for (key, value) in [
        ("recordsPerPage", 25_001u64),
        ("pageBytes", 16 * 1024 * 1024 + 1),
        ("cursorBytes", 16 * 1024 + 1),
        ("recordsPerPage", 0),
    ] {
        let mut v = github();
        v["github"]["limits"] = json!({ key: value });
        assert_eq!(code(v), "pipeline_limit_out_of_range", "{key}={value}");
    }
}

#[test]
fn the_ceiling_itself_is_allowed() {
    let mut v = github();
    v["github"]["limits"] = json!({
        "recordsPerPage": CEILING_LIMITS.records_per_page,
        "pageBytes": CEILING_LIMITS.page_bytes,
        "cursorBytes": CEILING_LIMITS.cursor_bytes,
    });
    check(v).unwrap();
}

#[test]
fn keyless_merge_replacing_and_replace_by_parent_are_refused() {
    for disposition in ["merge", "replacing", "replace_by_parent"] {
        let v = json!({ "p": { "source": "f", "resources": {
            "r": { "disposition": disposition }
        }}});
        assert_eq!(code(v), "pipeline_resource_needs_key", "{disposition}");
    }
}

#[test]
fn replace_by_parent_takes_a_merge_key() {
    let v = json!({ "p": { "source": "f", "resources": {
        "r": { "disposition": "replace_by_parent", "mergeKey": ["order_id"] }
    }}});
    check(v).unwrap();
}

#[test]
fn keyed_replacing_is_refused_until_its_fold_is_fenced() {
    let v = json!({ "p": { "source": "f", "resources": {
        "r": { "disposition": "replacing", "primaryKey": ["id"] }
    }}});
    assert_eq!(code(v), "pipeline_replacing_not_supported");
}

fn with_type(data_type: &str) -> serde_json::Value {
    json!({ "github": { "source": "f", "resources": {
        "issues": { "disposition": "append", "columns": { "id": { "dataType": data_type } } }
    }}})
}

#[test]
fn every_loader_column_type_passes() {
    for t in COLUMN_TYPES {
        check(with_type(t)).unwrap_or_else(|p| panic!("{t}: {p:?}"));
    }
}

#[test]
fn bigint_is_refused_and_named_big_int() {
    let p = check(with_type("bigint")).expect_err("refused");
    assert_eq!(p.code, "pipeline_column_type_unknown");
    assert_eq!(
        p.message,
        "Column \"id\" of resource \"issues\" of pipeline \"github\" names type \"bigint\", \
         which the page loader does not know. It knows text, double, bool, timestamp, date, time, \
         big_int, binary, json, wei."
    );
    let at = "pipelines.github.resources.issues.columns.id.dataType";
    assert_eq!(
        p.fix,
        format!("`bigint` → use `big_int`: set {at} to \"big_int\".")
    );
}

#[test]
fn an_unknown_column_type_suggests_the_loader_name_or_lists_them() {
    for (given, want) in [
        ("BIGINT", "big_int"),
        ("integer", "big_int"),
        ("string", "text"),
        ("float", "double"),
        ("boolean", "bool"),
        ("datetime", "timestamp"),
        ("jsonb", "json"),
        ("Text", "text"),
    ] {
        assert_eq!(suggest_column_type(given), Some(want), "{given}");
        let p = check(with_type(given)).expect_err(given);
        assert!(
            p.fix.contains(&format!("use `{want}`")),
            "{given}: {}",
            p.fix
        );
    }
    for given in ["decimal", "uuid", ""] {
        assert_eq!(suggest_column_type(given), None, "{given}");
        let p = check(with_type(given)).expect_err(given);
        assert_eq!(p.code, "pipeline_column_type_unknown");
        assert!(p.fix.contains("or remove it"), "{given}: {}", p.fix);
    }
}

#[test]
fn an_unknown_column_type_parses_and_only_the_check_refuses() {
    let parsed = parse(with_type("bigint")).unwrap();
    assert_eq!(
        parsed["github"].resources["issues"].columns["id"]
            .data_type
            .as_deref(),
        Some("bigint")
    );
}

#[test]
fn append_and_replace_need_no_key() {
    let v = json!({ "p": { "source": "f", "resources": {
        "a": { "disposition": "append" },
        "b": { "disposition": "replace" }
    }}});
    check(v).unwrap();
}

#[test]
fn builtin_sources_are_refused_cdc_by_name() {
    let mut v = github();
    v["github"]["source"] = json!("builtin:postgres_cdc");
    let p = check(v).unwrap_err();
    assert_eq!(p.code, "pipeline_builtin_not_supported");
    assert!(p.message.contains("D4"), "{}", p.message);
    let mut v = github();
    v["github"]["source"] = json!("builtin:sql_database");
    assert_eq!(code(v), "pipeline_builtin_not_supported");
}

#[test]
fn source_config_needs_a_builtin() {
    let mut v = github();
    v["github"]["sourceConfig"] = json!({ "owner": "x" });
    assert_eq!(code(v), "pipeline_source_config_with_function");
}

#[test]
fn only_airhouse_and_pipeline_concurrency() {
    let mut v = github();
    v["github"]["destination"] = json!("snowflake");
    assert_eq!(code(v), "pipeline_destination_not_supported");
    let mut v = github();
    v["github"]["concurrency"] = json!("resource");
    assert_eq!(code(v), "pipeline_concurrency_not_supported");
}

#[test]
fn more_than_eight_pipelines_is_refused() {
    let mut v = serde_json::Map::new();
    for i in 0..=MAX_PIPELINES {
        v.insert(
            format!("p{i}"),
            json!({ "source": "f", "resources": { "r": { "disposition": "append" } } }),
        );
    }
    assert_eq!(code(serde_json::Value::Object(v)), "pipelines_too_many");
}

#[test]
fn a_pipeline_with_no_resources_is_refused() {
    let v = json!({ "p": { "source": "f", "resources": {} } });
    assert_eq!(code(v), "pipeline_no_resources");
}

#[test]
fn pipeline_names_fit_the_fence_the_group_and_the_dedupe_key() {
    for ok in ["github", "a", "pull_2", &"a".repeat(MAX_PIPELINE_NAME_LEN)] {
        assert!(is_pipeline_name(ok), "{ok}");
    }
    for bad in [
        "",
        "Github",
        "1github",
        "_github",
        "git-hub",
        "git/hub",
        "git:hub",
        &"a".repeat(MAX_PIPELINE_NAME_LEN + 1),
    ] {
        assert!(!is_pipeline_name(bad), "{bad}");
    }
    assert_eq!(
        format!("_aw_fence__{}", "a".repeat(MAX_PIPELINE_NAME_LEN)).len(),
        63
    );
}

#[test]
fn an_invalid_pipeline_name_is_refused() {
    let v =
        json!({ "Git-Hub": { "source": "f", "resources": { "r": { "disposition": "append" } } } });
    assert_eq!(code(v), "pipeline_name_invalid");
}

#[test]
fn resource_names_follow_the_append_rule_and_leave_aw_alone() {
    for ok in ["issues", "_issues", "a1", &"a".repeat(63)] {
        assert!(is_resource_name(ok), "{ok}");
    }
    for bad in [
        "",
        "Issues",
        "1issues",
        "is-sues",
        "_aw_pipeline_pages",
        "_aw_fence__x",
        &"a".repeat(64),
    ] {
        assert!(!is_resource_name(bad), "{bad}");
    }
    let v =
        json!({ "p": { "source": "f", "resources": { "_aw_x": { "disposition": "append" } } } });
    assert_eq!(code(v), "pipeline_resource_name_invalid");
}

#[test]
fn pipeline_from_manifest_reads_one_pipeline() {
    let manifest = json!({ "pipelines": github() });
    let p = pipeline_from_manifest(Some(&manifest), "github")
        .unwrap()
        .unwrap();
    assert_eq!(p.source, "pull-github");
    assert_eq!(pipeline_from_manifest(Some(&manifest), "slack"), Ok(None));
    assert_eq!(pipeline_from_manifest(Some(&json!({})), "github"), Ok(None));
    assert_eq!(pipeline_from_manifest(None, "github"), Ok(None));
}

#[test]
fn an_unknown_key_is_named_with_its_path() {
    let mut v = github();
    v["github"]["resources"]["issues"]["columns"]["id"]["nullable"] = json!(true);
    let p = parse(v).unwrap_err();
    assert_eq!(p.code, "pipelines_invalid");
    assert!(
        p.message
            .contains("pipelines.github.resources.issues.columns.id.nullable"),
        "{}",
        p.message
    );
}

#[test]
fn a_written_null_or_source_config_is_not_an_unknown_key() {
    let mut v = github();
    v["github"]["limits"] = serde_json::Value::Null;
    v["github"]["sourceConfig"] = json!({ "nested": { "any": ["shape"] } });
    parse(v).unwrap();
}

/// A newer release's keys in a stored manifest: this one reads past them.
#[test]
fn a_stored_manifest_with_newer_keys_still_reads() {
    let mut block = github();
    block["github"]["description"] = json!("issues from GitHub");
    block["github"]["limits"]["rowsPerSecond"] = json!(10);
    block["github"]["resources"]["issues"]["retention"] = json!("30d");
    let manifest = json!({ "pipelines": block });
    let p = pipeline_from_manifest(Some(&manifest), "github")
        .unwrap()
        .unwrap();
    assert_eq!(p.resources["issues"].disposition, Disposition::Merge);
    assert_eq!(p.limits(), DEFAULT_LIMITS);
}

/// A value this release cannot read is that pipeline's error, reported, and
/// it does not hide the app's other pipelines.
#[test]
fn an_unreadable_pipeline_is_an_error_and_hides_no_other() {
    let mut block = github();
    block["newer"] = json!({ "source": "f", "resources": {
        "r": { "disposition": "scd2", "primaryKey": ["id"] }
    }});
    let manifest = json!({ "pipelines": block });
    let p = pipeline_from_manifest(Some(&manifest), "newer").unwrap_err();
    assert_eq!(p.code, "pipeline_unreadable");
    assert!(p.message.contains("scd2"), "{}", p.message);
    assert!(
        pipeline_from_manifest(Some(&manifest), "github")
            .unwrap()
            .is_some()
    );
}
