//! A request's user is attached only through `oxy_authn::attach_user`, which
//! leaves the kernel's `RequestPrincipal` beside it (domain S5, 2026-12-02).
//!
//! `oxy-access` reads the principal, never `AuthenticatedUser`. A few of
//! its arms admit when there is no principal, because they used to admit when
//! there was no user: `app_scope_guard`'s pass-through, `enforce_guard`'s
//! `existing_allow` and the role guards' legacy verdict when facts are
//! unknown. Those arms are right only while "no principal" means "no user". A
//! user inserted on its own, without the principal, would reach them as
//! unauthenticated and skip the model's subtraction: fail open, and nothing
//! would fail to compile.
//!
//! So this guard finds every extension insert (`.insert(..)`, and
//! `.layer(Extension(..))`) whose value is a user, and pins the files allowed to
//! make one. Everything else attaches through `attach_user`. A pinned test
//! fixture that layers a user itself must also layer the principal
//! (`oxy_authn::request_principal`), and the scan checks that it does.
//!
//! It reads text, so it pins what a reviewer would grep for. A value counts as
//! a user when it names `AuthenticatedUser`, `machine_publisher` or
//! `with_credential(`, or when its last path segment is a conventional user
//! name (`user`, `actor`, `who`, …) or a binding the same file types as
//! `AuthenticatedUser` (`x: &AuthenticatedUser`, `let x = AuthenticatedUser`,
//! `fn x(..) -> AuthenticatedUser`). A user under an unusual name, in a file
//! that never types it, escapes it; that is the kind of thing review is for.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use regex::Regex;

/// Names a user value conventionally goes by.
const USER_NAMES: &[&str] = &[
    "account_user",
    "actor",
    "admin",
    "guest",
    "member",
    "minter",
    "operator",
    "owner",
    "person",
    "requester",
    "staff",
    "u",
    "user",
    "users",
    "who",
];

/// A file allowed to insert a user, and why.
struct Allowed {
    file: &'static str,
    /// Must the file also layer the principal (`request_principal(`)?
    layers_principal: bool,
}

const fn fixture(file: &'static str) -> Allowed {
    Allowed {
        file,
        layers_principal: true,
    }
}

/// Sorted by `file`, but for the custom-apps fixtures (`@ca-tests/…`: the path inside the
/// crate's `tests`, whichever custom-apps crate holds it, `custom_apps.rs`).
const ALLOWED: &[Allowed] = &[
    // Router fixtures that layer a test user, beside the principal.
    fixture("@ca-tests/integration/custom_app_functions_manual_run.rs"),
    fixture("../github/api/tests/integration/installation_fixture.rs"),
    fixture("../notifications/api/tests/integration/platform_notices/ask_finished.rs"),
    fixture("../previews/api/tests/integration/preview_routes/fixture.rs"),
    fixture("../previews/api/tests/integration/previews_e2e/fixture.rs"),
    fixture("../previews/api/tests/integration/previews_from_git/fixture.rs"),
    fixture("../previews/api/tests/integration/workspace_previews_lifecycle.rs"),
    fixture("../previews/api/tests/integration/workspace_previews_serving.rs"),
    fixture("../tenancy/api/tests/integration/onboarding_write_guards.rs"),
    fixture("../threads/api/tests/integration/queued_chat_run.rs"),
    // `RefuseSandboxAgent`'s tests: app-core reads the user and the marker
    // itself and never reaches an `oxy-access` read.
    Allowed {
        file: "../infrastructure/app-core/src/agent_refusal.rs",
        layers_principal: false,
    },
    // `RequestActor::from_parts`' tests: the actor is app-core's own read.
    Allowed {
        file: "../infrastructure/app-core/src/audit/actor_tests.rs",
        layers_principal: false,
    },
    // `attach_user` itself: the user, the marker and the principal together.
    Allowed {
        file: "../identity/authn/src/caller_parts.rs",
        layers_principal: false,
    },
    // `seen.insert(u)`: a set of recipient user ids, not a request.
    Allowed {
        file: "../notifications/core/src/recipients.rs",
        layers_principal: false,
    },
    // Up from `oxy-api-custom-apps`' group with the agent piece's cases (domain CA3).
    fixture("../server/tests/integration/recovery_requester_record.rs"),
    fixture("../composition/workspace-runtime/tests/integration/airway_fleet_control.rs"),
    fixture("../composition/workspace-runtime/tests/integration/analytics_run_thread_access.rs"),
    fixture("../composition/workspace-runtime/tests/integration/analytics_start_failure_sse.rs"),
    fixture("../composition/workspace-runtime/tests/integration/coordinator_any_replica.rs"),
    fixture("../composition/workspace-runtime/tests/integration/factory_access.rs"),
    fixture("../composition/workspace-runtime/tests/integration/run_routes_workspace_scope.rs"),
];

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            if name != "target" && !name.starts_with('.') {
                rust_files(&path, out);
            }
        } else if name.ends_with(".rs") {
            out.push(path);
        }
    }
}

/// Every `.rs` file under `crates/` but this crate's, as `(../<crate>/…, text)`.
fn scanned_files() -> Vec<(String, String)> {
    let root = crate::guards_root();
    let crates = root.join("..");
    let mut files = Vec::new();
    rust_files(&crates, &mut files);
    assert!(
        files.len() > 100,
        "walked only {} files: the scan would pass by finding nothing",
        files.len()
    );
    let guards = crate::guards_dir()
        .canonicalize()
        .expect("crates/tooling/guards");
    files
        .into_iter()
        .filter(|p| !p.canonicalize().is_ok_and(|p| p.starts_with(&guards)))
        .filter_map(|path| {
            let text = std::fs::read_to_string(&path).ok()?;
            let rel = path.strip_prefix(&crates).ok()?.display().to_string();
            Some((
                crate::custom_apps::neutral(&format!("../{}", rel.replace('\\', "/"))),
                text,
            ))
        })
        .collect()
}

/// The text inside the parentheses opened just before `from`, whitespace
/// collapsed.
fn argument(text: &str, from: usize) -> String {
    let mut depth = 1usize;
    let mut end = text.len();
    for (i, c) in text[from..].char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            end = from + i;
            break;
        }
    }
    text[from..end]
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// The values inserted into extensions (or any `.insert(`), with their line.
fn inserted_values(text: &str) -> Vec<(usize, String)> {
    let site = Regex::new(r"\.insert\(|\.layer\(\s*(?:axum::)?(?:extract::)?Extension\(")
        .expect("pattern");
    site.find_iter(text)
        .map(|m| {
            let line = text[..m.start()].matches('\n').count() + 1;
            (line, argument(text, m.end()))
        })
        .collect()
}

/// The bindings this file types as `AuthenticatedUser`.
fn typed_users(text: &str) -> BTreeSet<String> {
    let user = r"(?:oxy_authz::)?AuthenticatedUser\b";
    let patterns = [
        format!(r"\b([a-z_][a-z0-9_]*)\s*:\s*&?\s*{user}"),
        format!(r"\blet\s+(?:mut\s+)?([a-z_][a-z0-9_]*)\s*=\s*{user}"),
        format!(r"\bfn\s+([a-z_][a-z0-9_]*)\s*\([^)]*\)\s*->\s*{user}"),
    ];
    patterns
        .iter()
        .flat_map(|p| {
            let re = Regex::new(p).expect("pattern");
            re.captures_iter(text)
                .map(|c| c[1].to_string())
                .collect::<Vec<_>>()
        })
        .collect()
}

/// Is `value`, an inserted expression, a user?
fn is_user(value: &str, typed: &BTreeSet<String>) -> bool {
    if ["AuthenticatedUser", "machine_publisher", "with_credential("]
        .iter()
        .any(|needle| value.contains(needle))
    {
        return true;
    }
    // A plain path or call, `a.b`, `f(..)`, `a.b.clone()`: its last segment
    // before any call names what it is.
    let path = Regex::new(r"^[&*]*\s*([A-Za-z_][A-Za-z0-9_.]*?)(?:\(.*\))?(?:\.clone\(\))?$")
        .expect("pattern");
    let Some(caps) = path.captures(value) else {
        return false;
    };
    let last = caps[1].rsplit('.').next().unwrap_or_default();
    USER_NAMES.contains(&last) || typed.contains(last)
}

/// `(file, line: value)` for every user inserted anywhere under `crates/`.
fn user_inserts() -> Vec<(String, String)> {
    let mut found = Vec::new();
    for (rel, text) in scanned_files() {
        let typed = typed_users(&text);
        for (line, value) in inserted_values(&text) {
            if is_user(&value, &typed) {
                found.push((rel.clone(), format!("{line}: {value}")));
            }
        }
    }
    found
}

#[test]
fn a_user_is_attached_only_through_attach_user() {
    let found = user_inserts();
    let files: BTreeSet<&str> = found.iter().map(|(f, _)| f.as_str()).collect();
    let allowed: BTreeSet<&str> = ALLOWED.iter().map(|a| a.file).collect();
    // A pin names one file: a neutral custom-apps pin two crates both satisfy would
    // pin both.
    let scanned = scanned_files();
    for a in ALLOWED {
        let n = scanned.iter().filter(|(rel, _)| rel == a.file).count();
        assert!(
            n <= 1,
            "{} labels {n} files: a pin must name one file",
            a.file
        );
    }
    let unpinned: Vec<String> = found
        .iter()
        .filter(|(f, _)| !allowed.contains(f.as_str()))
        .map(|(f, site)| format!("  {f}:{site}"))
        .collect();
    let stale: Vec<&&str> = allowed.difference(&files).collect();
    assert!(
        unpinned.is_empty() && stale.is_empty(),
        "\nA request's user must be attached through `oxy_authn::attach_user`, which \
         leaves the `RequestPrincipal` authorization reads beside it. A user on its own \
         reads as unauthenticated to `oxy-access`, and the arms that admit an \
         unauthenticated request then skip the model: fail open.\n\n\
         Inserted outside the pinned files:\n{}\n\nPinned but no longer inserting a user: \
         {stale:?}\n\nUse `attach_user`; a test fixture that must layer the user itself \
         also layers `oxy_authn::request_principal(..)` and is pinned in ALLOWED in \
         crates/tooling/guards/tests/integration/users_attach_with_their_principal.rs with the \
         reason.\n",
        unpinned.join("\n")
    );
}

#[test]
fn a_pinned_fixture_layers_the_principal_beside_its_user() {
    let files = scanned_files();
    let missing: Vec<&str> = ALLOWED
        .iter()
        .filter(|a| a.layers_principal)
        .filter(|a| {
            !files
                .iter()
                .any(|(rel, text)| rel == a.file && text.contains("request_principal("))
        })
        .map(|a| a.file)
        .collect();
    assert!(
        missing.is_empty(),
        "\nThese fixtures layer a user without `oxy_authn::request_principal(..)` beside \
         it, so authorization reads their requests as unauthenticated:\n  {}\n",
        missing.join("\n  ")
    );
}

#[test]
fn the_scan_recognises_the_shapes_it_pins() {
    let typed: BTreeSet<String> = ["caller".to_string()].into();
    for user in [
        "user",
        "user.clone()",
        "who.user.clone()",
        "resolved.user",
        "user.with_credential(credential.clone())",
        "minter(\"a@b.c\")",
        "caller.clone()",
        "AuthenticatedUser::machine_publisher()",
    ] {
        assert!(is_user(user, &typed), "{user} is a user");
    }
    for other in [
        "credential.clone()",
        "ctx",
        "PrincipalFacts { member_orgs: vec![] }",
        "db",
    ] {
        assert!(!is_user(other, &typed), "{other} is not a user");
    }
    let text = "fn minter(email: &str) -> AuthenticatedUser {\nlet admin: &AuthenticatedUser = x;";
    let found = typed_users(text);
    assert!(
        found.contains("minter") && found.contains("admin"),
        "{found:?}"
    );
}
