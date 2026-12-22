//! `ctx.user` as the isolate sees it.

use super::*;

fn full_identity() -> CtxUser {
    CtxUser {
        id: "11111111-1111-1111-1111-111111111111".into(),
        email: Some("ada@acme.com".into()),
        org_id: "22222222-2222-2222-2222-222222222222".into(),
        name: Some("Ada Lovelace".into()),
        picture: Some("https://cdn.example/ada.png".into()),
        app_role: Some("admin".into()),
        org_role: Some("member".into()),
        teams: vec![CtxTeam {
            id: "33333333-3333-3333-3333-333333333333".into(),
            name: "Finance".into(),
        }],
        kind: CtxIdentityKind::User,
        device: None,
        reach: oxy_custom_apps_runtime::function_ctx::CtxReach {
            everywhere: true,
            via: Some("app-admin"),
            locations: Vec::new(),
        },
        positions: vec![CtxPosition {
            id: "66666666-6666-6666-6666-666666666666".into(),
            name: "Shift lead".into(),
            scope: "location".into(),
            location_id: Some("55555555-5555-5555-5555-555555555555".into()),
        }],
    }
}

/// The wire contract the SDK's `OxyFunctionUser` is typed against. Every key
/// here is camelCase — `org_id` shipped snake-cased once and made the
/// documented `ctx.user.orgId` read `undefined`, so the casing is pinned.
#[test]
fn ctx_user_serializes_the_documented_camel_case_keys() {
    let json: serde_json::Value = serde_json::to_value(full_identity()).unwrap();
    assert_eq!(json["orgId"], "22222222-2222-2222-2222-222222222222");
    assert_eq!(json["appRole"], "admin");
    assert_eq!(json["orgRole"], "member");
    assert_eq!(json["name"], "Ada Lovelace");
    assert_eq!(json["picture"], "https://cdn.example/ada.png");
    assert_eq!(json["kind"], "user");
    assert_eq!(json["teams"][0]["name"], "Finance");
    assert!(
        json.get("org_id").is_none(),
        "the host serializes orgId; the snake alias is added in __buildCtx, not here"
    );
}

#[test]
fn a_frontline_user_serializes_email_as_null_not_absent_and_not_empty() {
    // The contract app code branches on. `null` is load-bearing three ways:
    // `""` would look like an address to `ctx.email.send` and to any string
    // concat; an ABSENT key reads as `undefined`, which a `=== null` check
    // misses; and only an explicit null lets a function say "this person
    // cannot be emailed" without guessing.
    let json: serde_json::Value = serde_json::to_value(CtxUser {
        id: "11111111-1111-1111-1111-111111111111".into(),
        email: None,
        org_id: "22222222-2222-2222-2222-222222222222".into(),
        name: Some("Maria S.".into()),
        picture: None,
        app_role: None,
        org_role: None,
        teams: Vec::new(),
        kind: CtxIdentityKind::User,
        device: None,
        reach: oxy_custom_apps_runtime::function_ctx::CtxReach {
            everywhere: false,
            via: None,
            locations: Vec::new(),
        },
        positions: Vec::new(),
    })
    .unwrap();
    assert_eq!(
        json.get("email"),
        Some(&serde_json::Value::Null),
        "email must be present and null, never omitted or empty: {json}"
    );
}

/// A schedule tick runs under the org owner's `user_id` but has no human
/// behind it. Absent human fields are what lets a function tell the two
/// apart without sniffing the synthetic email.
#[test]
fn system_identity_omits_every_human_field() {
    let json: serde_json::Value = serde_json::to_value(CtxUser {
        email: Some("schedule+rollup@system.oxy".into()),
        name: None,
        picture: None,
        org_role: None,
        teams: Vec::new(),
        kind: CtxIdentityKind::System,
        ..full_identity()
    })
    .unwrap();
    assert_eq!(json["kind"], "system");
    for absent in ["name", "picture", "orgRole"] {
        assert!(json.get(absent).is_none(), "{absent} must be absent");
    }
    assert_eq!(json["teams"], serde_json::json!([]));
}

/// A frontline device's call: the exact `ctx.user` a function sees. Not a
/// person and not the platform — no email, no name, no role of any kind, no
/// teams; `reach` is the device's own location; `device` says which one.
#[test]
fn a_device_identity_is_a_device_and_never_a_person_or_an_admin() {
    let json: serde_json::Value = serde_json::to_value(CtxUser {
        id: "44444444-4444-4444-4444-444444444444".into(),
        email: None,
        org_id: "22222222-2222-2222-2222-222222222222".into(),
        name: None,
        picture: None,
        app_role: None,
        org_role: None,
        teams: Vec::new(),
        kind: CtxIdentityKind::Device,
        device: Some(oxy_custom_apps_runtime::function_ctx::CtxDevice {
            id: "44444444-4444-4444-4444-444444444444".into(),
            location_id: Some("55555555-5555-5555-5555-555555555555".into()),
            org_id: "22222222-2222-2222-2222-222222222222".into(),
            name: "Front till".into(),
        }),
        reach: oxy_custom_apps_runtime::function_ctx::CtxReach {
            everywhere: false,
            via: None,
            locations: vec![uuid::Uuid::from_u128(
                0x55555555_5555_5555_5555_555555555555,
            )],
        },
        positions: Vec::new(),
    })
    .unwrap();
    assert_eq!(
        json,
        serde_json::json!({
            "id": "44444444-4444-4444-4444-444444444444",
            "email": null,
            "orgId": "22222222-2222-2222-2222-222222222222",
            "teams": [],
            "kind": "device",
            "device": {
                "id": "44444444-4444-4444-4444-444444444444",
                "locationId": "55555555-5555-5555-5555-555555555555",
                "orgId": "22222222-2222-2222-2222-222222222222",
                "name": "Front till"
            },
            "reach": {
                "everywhere": false,
                "via": null,
                "locations": ["55555555-5555-5555-5555-555555555555"]
            },
            "positions": []
        })
    );
}

/// `ctx.user.positions`: always present, `locationId` a string for a position
/// held at a place and `null` for one held across the org, and a system run's
/// is the empty list (not absent), so `ctx.user.positions.some(..)` never
/// throws.
#[test]
fn positions_are_always_present_with_the_documented_keys() {
    let json = serde_json::to_value(full_identity()).unwrap();
    assert_eq!(
        json["positions"],
        serde_json::json!([{
            "id": "66666666-6666-6666-6666-666666666666",
            "name": "Shift lead",
            "scope": "location",
            "locationId": "55555555-5555-5555-5555-555555555555"
        }])
    );
    let org_wide = serde_json::to_value(CtxPosition {
        id: "77777777-7777-7777-7777-777777777777".into(),
        name: "Area Manager".into(),
        scope: "franchisor".into(),
        location_id: None,
    })
    .unwrap();
    assert_eq!(org_wide["locationId"], serde_json::Value::Null);
    let system = serde_json::to_value(CtxUser {
        kind: CtxIdentityKind::System,
        positions: Vec::new(),
        ..full_identity()
    })
    .unwrap();
    assert_eq!(system["positions"], serde_json::json!([]));
}

/// Every non-device identity leaves `device` out, so `ctx.user.device` is
/// `undefined` for a person and a schedule alike.
#[test]
fn a_person_or_a_schedule_carries_no_device() {
    let json = serde_json::to_value(full_identity()).unwrap();
    assert!(json.get("device").is_none(), "{json}");
}

/// The isolate's view, end to end: `ctx.user.orgId` is what the SDK types
/// promise, and the legacy `ctx.user.org_id` still resolves so functions
/// written against the shipped snake key keep working.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn isolate_sees_camel_case_identity_and_the_legacy_org_id_alias() {
    let (result, _host) = run_with_mock_ctx(
        r#"
            export default async (req, ctx) => Response.json({
                orgId: ctx.user.orgId,
                legacy: ctx.user.org_id,
                name: ctx.user.name,
                orgRole: ctx.user.orgRole,
                team: ctx.user.teams[0].name,
                kind: ctx.user.kind,
                position: ctx.user.positions[0].name,
                placed: ctx.user.positions[0].locationId,
            });
        "#,
        InvocationCtx {
            user: full_identity(),
            env: Default::default(),
            airhouse_schema: None,
            channel: "production".into(),
            build_id: uuid::Uuid::nil(),
            event: None,
            delivery: None,
            caller: None,
            task: None,
            mail: None,
            nested: false,
        },
    )
    .await;

    let body = result.expect("function must resolve").body;
    let parsed: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(parsed["position"], "Shift lead");
    assert_eq!(parsed["placed"], "55555555-5555-5555-5555-555555555555");
    assert_eq!(parsed["orgId"], "22222222-2222-2222-2222-222222222222");
    assert_eq!(
        parsed["legacy"], parsed["orgId"],
        "the back-compat mirror must track orgId, not drift from it"
    );
    assert_eq!(parsed["name"], "Ada Lovelace");
    assert_eq!(parsed["orgRole"], "member");
    assert_eq!(parsed["team"], "Finance");
    assert_eq!(parsed["kind"], "user");
}

/// `ctx.app` carries the build the invocation was started with — the
/// `app_builds.id` the browser shell injects as `__OXY_APP__.buildId` — and
/// the environment, as one frozen value: a handler can read which build
/// produced a record but cannot relabel it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn isolate_sees_the_build_id_it_was_started_with() {
    let build = uuid::Uuid::parse_str("44444444-4444-4444-4444-444444444444").unwrap();
    let (result, _host) = run_with_mock_ctx(
        r#"
            export default async (req, ctx) => {
                const before = ctx.app.buildId;
                try { ctx.app.buildId = "relabelled"; } catch (_) {}
                return Response.json({
                    buildId: ctx.app.buildId,
                    unchanged: ctx.app.buildId === before,
                    environment: ctx.app.environment,
                    channel: ctx.channel,
                    frozen: Object.isFrozen(ctx.app),
                });
            };
        "#,
        InvocationCtx {
            user: full_identity(),
            env: Default::default(),
            airhouse_schema: None,
            channel: "staging".into(),
            build_id: build,
            event: None,
            delivery: None,
            caller: None,
            task: None,
            mail: None,
            nested: false,
        },
    )
    .await;

    let body = result.expect("function must resolve").body;
    let parsed: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(parsed["buildId"], build.to_string());
    assert_eq!(
        parsed["unchanged"], true,
        "ctx.app.buildId must be read-only"
    );
    assert_eq!(parsed["environment"], "staging");
    assert_eq!(parsed["environment"], parsed["channel"]);
    assert_eq!(parsed["frozen"], true);
}
