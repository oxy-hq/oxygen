use serde_json::json;

use super::*;

const APP: Uuid = Uuid::from_u128(0x5c4ed);

fn specs() -> Vec<(String, serde_json::Value)> {
    vec![
        (
            "refresh".into(),
            json!({ "schedule": "0 * * * *", "timezone": "Europe/Paris" }),
        ),
        ("route-only".into(), json!({ "route": true })),
        (
            "nightly".into(),
            json!({ "schedule": "0 3 * * *", "retries": { "maxAttempts": 3 } }),
        ),
    ]
}

/// Production keeps the identity it always had: `<app_id>/<function>`,
/// named `fn:<app_id>/<function>`, UTC unless the manifest says otherwise.
#[test]
fn production_rows_keep_the_two_segment_identity() {
    let rows = wanted(APP, Scope::Production, &specs());
    let refs: Vec<(String, String, String)> = rows
        .iter()
        .map(|r| (r.target_ref.clone(), r.name.clone(), r.timezone.clone()))
        .collect();
    let row = |function: &str, timezone: &str| {
        let target_ref = format!("{APP}/{function}");
        (
            target_ref.clone(),
            format!("fn:{target_ref}"),
            timezone.to_string(),
        )
    };
    assert_eq!(
        refs,
        vec![row("refresh", "Europe/Paris"), row("nightly", "UTC")]
    );
    assert!(
        rows.iter()
            .all(|r| r.target_kind == "function" && r.enabled)
    );
}

/// An environment's rows name it in the middle segment, and only functions
/// that declare a schedule get one.
#[test]
fn an_environments_rows_name_it() {
    let rows = wanted(APP, Scope::Environment("dev-a1"), &specs());
    let refs: Vec<String> = rows.iter().map(|r| r.target_ref.clone()).collect();
    assert_eq!(
        refs,
        vec![
            format!("{APP}/dev-a1/refresh"),
            format!("{APP}/dev-a1/nightly")
        ]
    );
    assert_eq!(rows[0].name, format!("fn:{APP}/dev-a1/refresh"));
}

/// The rule that keeps production's promote off every environment's rows,
/// and each environment off the others'.
#[test]
fn each_scope_owns_its_own_rows_and_no_others() {
    let app = APP.to_string();
    let other = Uuid::from_u128(9).to_string();
    let production = format!("{app}/refresh");
    let staging = format!("{app}/staging/refresh");
    let sandbox = format!("{app}/dev-a1/refresh");
    let elsewhere = format!("{other}/refresh");
    let owns = |scope: Scope<'_>, raw: &str| {
        let target = FunctionScheduleRef::parse(raw).expect("a ref");
        scope.owns(&app, &target)
    };

    assert!(owns(Scope::Production, &production));
    assert!(
        !owns(Scope::Production, &staging),
        "a promote leaves staging's row"
    );
    assert!(
        !owns(Scope::Production, &sandbox),
        "a promote leaves a sandbox's row"
    );
    assert!(!owns(Scope::Production, &elsewhere));

    assert!(owns(Scope::Environment("dev-a1"), &sandbox));
    assert!(!owns(Scope::Environment("dev-a1"), &staging));
    assert!(!owns(Scope::Environment("dev-a1"), &production));
    assert!(owns(Scope::Environment("staging"), &staging));
}

/// The retry policy rides the row, as it did on production's.
#[test]
fn the_retry_policy_rides_the_row() {
    let rows = wanted(APP, Scope::Environment("staging"), &specs());
    let nightly = rows
        .iter()
        .find(|r| r.target_ref.ends_with("/nightly"))
        .expect("nightly");
    let refresh = rows
        .iter()
        .find(|r| r.target_ref.ends_with("/refresh"))
        .expect("refresh");
    assert_eq!(
        nightly
            .variables
            .as_ref()
            .map(|v| v.get("task_policy").is_some()),
        Some(true)
    );
    assert_eq!(refresh.variables, None, "no retry declared, no policy");
}

/// The concurrency group rides the row beside the retry policy, so the cron
/// fire writes the run into its group without reading a manifest. A block
/// publish would refuse is left off.
#[test]
fn the_concurrency_group_rides_the_row() {
    let specs = vec![
        (
            "drain".to_string(),
            json!({
                "schedule": "*/5 * * * *",
                "retries": { "maxAttempts": 3 },
                "concurrency": { "group": "model", "max": 1 }
            }),
        ),
        (
            "sweep".to_string(),
            json!({ "schedule": "0 * * * *", "concurrency": { "group": "model", "max": 1 } }),
        ),
        (
            "odd".to_string(),
            json!({ "schedule": "0 * * * *", "concurrency": { "group": "model", "max": 99 } }),
        ),
    ];
    let rows = wanted(APP, Scope::Production, &specs);
    let variables = |function: &str| {
        rows.iter()
            .find(|r| r.target_ref.ends_with(&format!("/{function}")))
            .and_then(|r| r.variables.clone())
    };
    let drain = variables("drain").expect("drain carries variables");
    assert_eq!(drain["concurrency"], json!({ "group": "model", "max": 1 }));
    assert!(drain.get("task_policy").is_some(), "{drain}");
    assert_eq!(
        variables("sweep"),
        Some(json!({ "concurrency": { "group": "model", "max": 1 } }))
    );
    assert_eq!(variables("odd"), None);
}

fn pipelines_manifest() -> serde_json::Value {
    json!({
        "pipelines": {
            "github": {
                "source": "pull-github",
                "schedule": "*/15 * * * *",
                "resources": {
                    "pulls": { "disposition": "append" },
                    "issues": { "disposition": "merge", "primaryKey": ["id"] }
                }
            },
            "on_demand": {
                "source": "pull-x",
                "resources": { "rows": { "disposition": "append" } }
            }
        }
    })
}

/// A pipeline that declares a `schedule` gets one row, `pl:`-named, with
/// its source and its resources in run (name) order; one without gets none.
#[test]
fn a_scheduled_pipeline_gets_one_row_in_each_scope() {
    let manifest = pipelines_manifest();
    let rows = wanted_pipelines(APP, Scope::Production, Some(&manifest)).unwrap();
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row.target_kind, "pipeline");
    assert_eq!(row.target_ref, format!("{APP}/github"));
    assert_eq!(row.name, format!("pl:{APP}/github"));
    assert_eq!(row.cron_expr, "*/15 * * * *");
    assert_eq!(row.timezone, "UTC");
    let vars: FireVariables = serde_json::from_value(row.variables.clone().unwrap()).unwrap();
    assert_eq!(vars.source_function, "pull-github");
    assert_eq!(vars.resources, vec!["issues", "pulls"]);
    let env = wanted_pipelines(APP, Scope::Environment("dev-a1"), Some(&manifest)).unwrap();
    assert_eq!(env[0].target_ref, format!("{APP}/dev-a1/github"));
    assert!(
        wanted_pipelines(APP, Scope::Production, None)
            .unwrap()
            .is_empty()
    );
}

/// A stored manifest a newer release wrote: a key this release does not know
/// is read past, and a pipeline it cannot read at all is an error (the
/// caller then retires nothing), never "no pipelines".
#[test]
fn a_newer_manifest_keeps_its_pipeline_schedules() {
    let mut manifest = pipelines_manifest();
    manifest["pipelines"]["github"]["description"] = json!("from a newer release");
    manifest["pipelines"]["github"]["resources"]["pulls"]["retention"] = json!("30d");
    let rows = wanted_pipelines(APP, Scope::Production, Some(&manifest)).unwrap();
    assert_eq!(rows.len(), 1, "the scheduled pipeline is still wanted");
    assert_eq!(rows[0].target_ref, format!("{APP}/github"));

    let mut newer = pipelines_manifest();
    newer["pipelines"]["on_demand"]["resources"]["rows"]["disposition"] = json!("scd2");
    let why = wanted_pipelines(APP, Scope::Production, Some(&newer)).unwrap_err();
    assert!(why.contains("on_demand"), "{why}");
    let broken = json!({ "pipelines": { "x": 1 } });
    assert!(wanted_pipelines(APP, Scope::Production, Some(&broken)).is_err());
    let not_a_block = json!({ "pipelines": [] });
    assert!(wanted_pipelines(APP, Scope::Production, Some(&not_a_block)).is_err());
}

/// Each kind's apply sees only its own rows: a pipeline ref is never a
/// function's, nor another scope's.
#[test]
fn a_pipeline_row_is_owned_by_its_kind_and_scope() {
    let app = APP.to_string();
    let prod = format!("{APP}/github");
    let env = format!("{APP}/dev-a1/github");
    assert!(Kind::Pipeline.owns(Scope::Production, &app, &prod));
    assert!(!Kind::Pipeline.owns(Scope::Production, &app, &env));
    assert!(Kind::Pipeline.owns(Scope::Environment("dev-a1"), &app, &env));
    assert!(!Kind::Pipeline.owns(Scope::Production, "other", &prod));
    assert_eq!(Kind::Pipeline.target_kind(), "pipeline");
    assert_eq!(Kind::Function.target_kind(), "function");
}
