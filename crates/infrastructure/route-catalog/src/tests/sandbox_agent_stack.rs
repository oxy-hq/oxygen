//! Stack coverage for the sandbox agent token (sandbox agent credential
//! design §3.2 and §7.2).
//!
//! A row of the route allow-list is honoured only if **every** decision its
//! stack makes — the mount's layers, then the handler — is one the token's
//! reach covers. The model covers four actions and refuses the rest, so a
//! layer added to the console that decides a fifth would 403 the whole loop
//! and say nothing about why. This restates §3.2's table, row by row, and
//! holds it to three things: the allow-list, the model, and the layers the
//! console actually mounts.

use std::collections::BTreeSet;

use oxy_access::{
    Action, EnvFacet, PlatformRole, PlatformStanding, PrincipalFacts, Resource, RoleCeiling,
    SandboxAgentReach, SandboxApp, Scope, TokenGrant, TokenReach, allows,
};
use oxy_custom_apps::sandbox_reach::SANDBOX_ALLOWED;
use uuid::Uuid;

use super::custom_apps_source::{self, lib_of_crate_holding};

const ORG: Uuid = Uuid::from_u128(0x0A);
const WORKSPACE: Uuid = Uuid::from_u128(0x0B);
const APP: Uuid = Uuid::from_u128(0x0C);
const TOKEN: Uuid = Uuid::from_u128(0x70);

/// What a decision is asked of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum On {
    /// The platform singleton: the console's two doors.
    Platform,
    /// "A sandbox that does not exist yet": listing and creating.
    NewSandbox,
    /// A sandbox the token created, of an app it is granted.
    OwnSandbox,
}

type Decision = (Action, On);

const CONSOLE: [Decision; 2] = [
    (Action::PlatformOps, On::Platform),
    (Action::PlatformApps, On::Platform),
];

/// §3.2's table: what the whole stack of each row decides. F1 and L1 are the
/// two rows the allow-list table does not carry (the serve tree and the
/// public router); they have a stack like any other.
fn stack_of(row: &str) -> Vec<Decision> {
    let own = (Action::AppNonProduction, On::OwnSandbox);
    let console = |handler: Decision| CONSOLE.into_iter().chain([handler]).collect();
    match row {
        "A1" | "A2" => Vec::new(),
        "E1" | "E2" => console((Action::AppNonProduction, On::NewSandbox)),
        "E3" | "E4" | "E5" | "C1" | "C2" | "C3" | "M1" | "M2" | "M3" | "M4" | "M5" | "M6"
        | "M7" | "M8" | "M9" | "M10" | "M11" | "M12" | "M13" | "R1" | "R2" | "R3" | "R4" | "S1"
        | "S2" | "S3" => console(own),
        "P1" => vec![own],
        // The tail, and the outbox that keeps what it would have sent: the
        // console's doors, then what L1's handler decides.
        "T1" | "T2" => CONSOLE
            .into_iter()
            .chain([own, (Action::AppAdmin, On::OwnSandbox)])
            .collect(),
        "F1" | "L1" => vec![own, (Action::AppAdmin, On::OwnSandbox)],
        other => panic!(
            "{other} is a row of the sandbox agent token's allow-list with no stated stack: \
             say here what its layers and its handler decide, and check the token covers it"
        ),
    }
}

fn every_row() -> Vec<&'static str> {
    let mut rows: Vec<&str> = SANDBOX_ALLOWED.iter().map(|allowed| allowed.row).collect();
    rows.extend(["F1", "L1"]);
    rows.sort_unstable();
    rows.dedup();
    rows
}

/// A Global Admin's facts as a request on the token carries them: the widest
/// minter, so what is refused below is refused by the token and nothing else.
fn token_facts() -> PrincipalFacts {
    let minter = PrincipalFacts {
        user_id: Uuid::from_u128(1),
        platform: Some(PlatformStanding {
            role: PlatformRole::GlobalAdmin,
            caps: PlatformRole::GlobalAdmin.caps(),
            scope: Scope::All,
        }),
        ..Default::default()
    };
    minter.narrowed_by(&TokenReach {
        all_access: false,
        platform: true,
        partner: false,
        grants: vec![TokenGrant {
            org_id: ORG,
            workspace_id: Some(WORKSPACE),
            ceiling: RoleCeiling::Admin,
        }],
        blocked_orgs: Vec::new(),
        sandbox_agent: Some(SandboxAgentReach {
            token_id: TOKEN,
            apps: vec![SandboxApp {
                app_id: APP,
                org_id: ORG,
                staging: false,
            }],
        }),
        app: None,
        ci_run: false,
    })
}

fn resource(on: On) -> Resource {
    let own = EnvFacet::Sandbox {
        created_by_token: Some(TOKEN),
    };
    match on {
        On::Platform => Resource::platform(),
        On::NewSandbox => Resource::app_environment(APP, ORG, EnvFacet::NewSandbox),
        On::OwnSandbox => Resource::app_environment(APP, ORG, own).published_from(WORKSPACE),
    }
}

/// Every resource a decision of the loop could be asked of, and the ones it
/// must not be: production, staging, a colleague's sandbox, no environment.
fn any_resource() -> Vec<Resource> {
    let colleague = EnvFacet::Sandbox {
        created_by_token: None,
    };
    vec![
        resource(On::Platform),
        resource(On::NewSandbox),
        resource(On::OwnSandbox),
        Resource::app(APP, ORG),
        Resource::app_environment(APP, ORG, EnvFacet::Production),
        Resource::app_environment(APP, ORG, EnvFacet::Staging),
        Resource::app_environment(APP, ORG, colleague),
        Resource::org(ORG),
        Resource::workspace(WORKSPACE, ORG),
    ]
}

/// The token is admitted by every decision its own loop makes.
#[test]
fn the_token_covers_every_decision_each_rows_stack_makes() {
    let token = token_facts();
    for row in every_row() {
        for (action, on) in stack_of(row) {
            assert!(
                allows(&token, action, &resource(on)),
                "{row}: its stack decides {action:?} on {on:?}, which the token does not cover — \
                 the loop is refused there"
            );
        }
    }
}

/// The loop needs exactly what the model covers: the four actions, and no
/// fifth the token holds for nothing.
#[test]
fn the_loop_decides_the_four_covered_actions_and_no_other() {
    let decided: BTreeSet<String> = every_row()
        .into_iter()
        .flat_map(stack_of)
        .map(|(action, _)| format!("{action:?}"))
        .collect();
    let token = token_facts();
    let covered: BTreeSet<String> = Action::ALL
        .into_iter()
        .filter(|action| any_resource().iter().any(|r| allows(&token, *action, r)))
        .map(|action| format!("{action:?}"))
        .collect();
    assert_eq!(decided, covered);
    assert_eq!(decided.len(), 4, "{decided:?}");
}

/// A decision of the loop holds only on the resource its row asks about: the
/// tenant ones never on production, staging, a colleague's sandbox, or an app
/// with no environment named.
#[test]
fn a_rows_decision_does_not_hold_off_its_own_resource() {
    let token = token_facts();
    let colleague = EnvFacet::Sandbox {
        created_by_token: None,
    };
    let elsewhere = [
        Resource::app(APP, ORG),
        Resource::app_environment(APP, ORG, EnvFacet::Production),
        Resource::app_environment(APP, ORG, EnvFacet::Staging),
        Resource::app_environment(APP, ORG, colleague),
    ];
    for action in [Action::AppNonProduction, Action::AppAdmin] {
        for resource in &elsewhere {
            assert!(
                !allows(&token, action, resource),
                "{action:?} on {resource:?}"
            );
        }
    }
    assert!(!allows(&token, Action::AppAdmin, &resource(On::NewSandbox)));
    for action in [Action::PlatformOps, Action::PlatformApps] {
        assert!(!allows(&token, action, &Resource::org(ORG)), "{action:?}");
    }
}

fn source(relative: &str) -> String {
    let path = super::repo_root().join("crates").join(relative);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

/// The `/customer-apps` nest of `oxy-api-custom-apps`' `routes()`: from its mount to
/// the end of the function, whole-line comments dropped (they carry parentheses
/// and name the symbols this reads).
fn console_nest(router: &str) -> String {
    let start = router
        .find("\"/customer-apps\",\n            admin::apps::guarded(")
        .expect("the /customer-apps nest is mounted in oxy-api-custom-apps");
    let end = router[start..]
        .find("/// What [`routes`] declares")
        .expect("the end of `routes()`");
    router[start..start + end]
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The byte range of the `admin::apps::guarded(…)` call in the nest: the
/// routes inside it are covered by the stack, the ones after it are not.
fn guarded_span(nest: &str) -> (usize, usize) {
    let open = nest
        .find("admin::apps::guarded(")
        .expect("the nest wears `admin::apps::guarded`")
        + "admin::apps::guarded".len();
    let mut depth = 0;
    let close = nest[open..]
        .char_indices()
        .find_map(|(at, c)| {
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                _ => {}
            }
            (depth == 0).then_some(open + at)
        })
        .expect("the guarded( call closes");
    (open, close)
}

/// The console's layers are the five the table's `CONSOLE` rows were written
/// from: two decide a platform action each, three decide none. A sixth layer
/// fails here until someone says what it decides — and if that is an action
/// the token does not cover, the loop is refused on every console row. They
/// are named once, in `admin::apps::guarded`, which the nest calls.
///
/// The fifth, `admin_scope::fence_path_ids` (#5026), decides no action: it
/// answers 404 for an `{org_id}` or `{workspace_id}` in the path outside the
/// reach the door recorded, and no row of the allow-list names either, so it
/// passes every console row through (checked below).
#[test]
fn the_console_mounts_the_layers_the_table_was_written_from() {
    let router = lib_of_crate_holding("admin/apps/mod.rs");
    let nest = console_nest(&router);
    guarded_span(&nest);
    assert_eq!(
        nest.matches(".layer(middleware::from_fn(").count()
            + nest
                .matches(".layer(middleware::from_fn_with_state(")
                .count(),
        0,
        "the /customer-apps nest layers something of its own: the stack is \
         `admin::apps::guarded`, and a layer added beside it covers one mount only"
    );

    let stack = custom_apps_source::source("admin/apps/mod.rs");
    let guarded = &stack[stack.find("pub fn guarded<S>").expect("guarded")..];
    let guarded = &guarded[..guarded.find("\n}\n").expect("end of guarded")];
    // Every layer of any kind counts: a stateless `from_fn`, a
    // `from_fn_with_state` (each of today's five, mounted with the platform
    // database port it reads through) or any other `.layer(`.
    let layers = guarded.matches(".layer(").count();
    assert_eq!(
        layers, 5,
        "`admin::apps::guarded` has {layers} layers: state in `stack_of` what the new one \
         decides, for every console row"
    );
    for layer in [
        "admin_scope::fence_path_ids",
        "block_admin_while_acting",
        "app_scope_guard::enforce_app_scope",
        "platform_cap_guard::require(Action::PlatformApps)",
        "oxy_owner_or_app_admin_guard_middleware",
    ] {
        assert!(
            guarded.contains(layer),
            "the stack no longer mounts {layer}"
        );
    }
    assert_eq!(guarded.matches("platform_cap_guard::require(").count(), 1);
    // The path-id fence decides no action, and refuses only a path naming an
    // org or a workspace: none of the token's rows does, so it covers them all.
    for allowed in SANDBOX_ALLOWED {
        assert!(
            !allowed.shape.contains("{org_id}") && !allowed.shape.contains("{workspace_id}"),
            "{} {} {} names an org or a workspace in its path: `fence_path_ids` fences it on \
             the reach the door recorded, so state in `stack_of` what that decides for the token",
            allowed.row,
            allowed.method,
            allowed.shape
        );
    }
    let door = source("access/core/src/oxy_owner_or_app_admin_guard.rs");
    assert!(
        door.contains("crate::Action::PlatformOps"),
        "the outer door no longer decides PlatformOps"
    );
}

/// P1 is mounted after the console's layers, so they do not cover it: its
/// stack is the handler's decision alone, as the table says.
#[test]
fn the_publish_route_is_mounted_outside_the_console_layers() {
    let router = lib_of_crate_holding("admin/apps/mod.rs");
    let nest = console_nest(&router);
    let (open, close) = guarded_span(&nest);
    // The route is the publish piece's (`oxy-api-custom-apps-publish`,
    // custom-apps split C10b), handed into the nest as `PublishRoutes`: its
    // `after_guard` router holds it, and is merged after the guarded call.
    let publish = nest
        .find(".merge(publish.after_guard)")
        .expect("the publish route is handed into the nest");
    assert!(publish > close, "P1 moved under the console layers");
    let piece = source("custom-apps/api-publish/src/lib.rs");
    let after_guard = &piece[piece
        .find("pub fn after_guard_routes(")
        .expect("the piece builds the publish route")..];
    let after_guard = &after_guard[..after_guard.find("\n}\n").expect("its end")];
    assert!(
        after_guard.contains("post(custom_apps_publish::publish_handler)")
            && after_guard.contains("DefaultBodyLimit::max(64 * 1024 * 1024)"),
        "the piece's `after_guard_routes` no longer mounts the publish handler with its 64 MB limit"
    );
    assert_eq!(
        after_guard.matches(".layer(").count(),
        1,
        "the publish route wears a layer beyond its body limit"
    );
    // The piece's console routes (promote, rollback, the publishers) are merged
    // inside the guarded call, so its layers apply, and add no layer of their own.
    let console = nest
        .find(".merge(publish.console)")
        .expect("the piece's console routes are handed into the nest");
    assert!(
        open < console && console < close,
        "the piece's console routes left the stack"
    );
    let console_routes = &piece[piece
        .find("pub fn console_routes(")
        .expect("the piece builds its console routes")..];
    let console_routes = &console_routes[..console_routes.find("\n}\n").expect("its end")];
    assert!(
        !console_routes.contains(".layer("),
        "the piece's console routes layer something"
    );
    assert!(
        stack_of("P1")
            .iter()
            .all(|(action, _)| *action == Action::AppNonProduction)
    );
    // Every other console row is registered inside the call, so they apply:
    // the sandbox routes arrive as the environments piece's console router
    // (custom-apps split C6), merged inside the call, and that router holds them.
    let environments = nest
        .find(".merge(environments.console)")
        .expect("the environments' console routes are merged into the nest");
    assert!(open < environments && environments < close);
    let piece = lib_of_crate_holding("custom_apps_sandboxes/handlers.rs");
    let console = &piece[piece
        .find("pub fn console_routes(")
        .expect("the environments piece builds its console routes")..];
    assert!(
        console.contains("\"/{id}/environments\""),
        "the sandbox routes left the environments piece's console routes"
    );
}
