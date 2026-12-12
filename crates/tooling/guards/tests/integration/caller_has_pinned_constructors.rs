//! The authorization caller (`oxy_authz::Caller`) is built, and its
//! per-request grant memo written, only where this file says.
//!
//! A `Caller` is who every authorization read believes is asking. Its parts
//! carry the token's reach, the service account's standing and a configured
//! service's platform standing, and its grant memo holds the platform grant the
//! request already read. So a caller built from invented parts, or a memo
//! written with an invented grant, holds whatever standing it claims, and
//! nothing would fail to compile. These doors are public only because their one
//! honest writer is another crate:
//!
//! - `Caller::from_parts` is called with the kernel's projection of the
//!   request's user and credential (`oxy_authz::caller_parts`), never with
//!   hand-built parts;
//! - the grant memo (`Caller::grant_memo`, `GrantMemo`) is reached only by the
//!   platform-standing read in `oxy_access::globals` and its tests;
//! - a configured service's platform standing is attached to a credential
//!   (`CredentialContext::with_service_standing`) only by the service-token
//!   path in `oxy-authn`. It was crate-visible while the type lived there (Q1
//!   P4a); the type moved to `oxy-authz` in Q1 P5, so the setter is public and
//!   this guard is its seal.
//!
//! This guard pins the exact set of files on each door, so a new caller fails
//! the build and has to be added here, where a reviewer sees it (C3a,
//! 2026-11-28; the widening C2 flagged in `internal-docs/crate-tiers.md`).
//! C3b and C4b add the custom-app and workspace-runtime sites that
//! authenticate a request themselves.
//!
//! It reads text, so it pins what a reviewer would grep for: a call through a
//! renamed import (`use oxy_authz::Caller as C; C::from_parts(..)`)
//! escapes it, and is the kind of thing review is for.

use std::path::{Path, PathBuf};

/// One door, and the files allowed through it.
struct Door {
    /// Literal substring, matched on non-comment lines.
    needle: &'static str,
    /// What the needle stands for, for the failure message.
    what: &'static str,
    /// The files (as `../<crate>/…`) that may contain it. Sorted.
    allowed: &'static [&'static str],
}

const DOORS: &[Door] = &[
    Door {
        needle: "Caller::from_parts(",
        what: "builds an authorization caller from parts",
        allowed: &[
            // `oxy_access::Caller::of`: the request's caller, from
            // `oxy_authz::caller_parts`.
            "../access/core/src/caller.rs",
            // `request_caller`, the workspace middleware's caller: the same
            // projection of the request's user and credential, carrying the
            // host's enforcer (`AppState.authz`), so workspace-runtime
            // enforces through the port without `oxy-access` (C4b).
            "../composition/workspace-runtime/src/request/authz_port.rs",
            // The custom-app gate's user (`GateUser::caller`): the data-plane
            // gate and the serve resolver authenticate the request themselves,
            // through `oxy_authz::RequestAuthenticator`, so they build
            // the request's caller from the user's `caller_parts` (the
            // credential's projection with the user row) and the surface's
            // enforcer (C3b-2, domain CA5).
            "@ca/core/gate_user.rs",
        ],
    },
    Door {
        needle: "CallerParts",
        what: "names the parts a caller is built from",
        allowed: &[
            // The projection's oracle test: the split projection against its
            // previous body, which read the service registry and so stays in
            // `oxy-authn` (domain CA5).
            "../identity/authn/src/caller_tests.rs",
            // `RequestActor` reads as its user to authorization: its
            // `Principal::caller_parts` is the projection of that user (S5).
            "../infrastructure/app-core/src/audit/actor.rs",
            // The enforcement port's root, which re-exports them (it was the
            // crate `contracts-authz` until V3-f folded it into `oxy-authz`).
            "../kernel/authz/src/port.rs",
            // The kernel authentication port, which carries a credential's
            // projection (`oxy_authz::credential_parts`) to a domain that
            // authenticates itself (domain CA5).
            "../kernel/authz/src/port/authn.rs",
            // `from_parts` and `without_credential`.
            "../kernel/authz/src/port/caller.rs",
            // Their definition.
            "../kernel/authz/src/port/caller_parts.rs",
            // The projection that fills them in, and `AuthenticatedUser`'s
            // `Principal` impl (`oxy-authn`'s `caller_parts.rs` until Q1 P5).
            "../kernel/authz/src/principal/projection.rs",
            // The kernel `Principal` trait, whose `caller_parts` returns them,
            // and `RequestPrincipal`, which holds the projection
            // authentication attached (domain S5).
            "../kernel/authz/src/principal/request_principal.rs",
            // The custom-app gate's user: the port's projection with the row
            // read after the user cache (domain CA5).
            "@ca/core/gate_user.rs",
        ],
    },
    Door {
        needle: "RequestPrincipal::new(",
        what: "builds the request principal authorization reads",
        allowed: &[
            // `oxy_authn::request_principal`, which `attach_user` calls at every
            // point a request's user is attached (domain S5).
            "../identity/authn/src/caller_parts.rs",
            // Its definition's own tests.
            "../kernel/authz/src/principal/request_principal.rs",
            // The custom-app gate's user, which holds the principal of the
            // credential the gate authenticated and the user row it read
            // (domain CA5).
            "@ca/core/gate_user.rs",
        ],
    },
    Door {
        needle: "with_service_standing(",
        what: "attaches a configured service's platform standing to a credential",
        allowed: &[
            // `ServiceToken::credential`: the standing its registry entry holds,
            // copied once when the `oxysvc_` request authenticated. The one
            // caller: the setter is public in `oxy-authz` only because this
            // file is another crate (Q1 P5).
            "../identity/authn/src/token/service.rs",
        ],
    },
    Door {
        needle: "grant_memo()",
        what: "reaches a caller's per-request platform grant memo",
        allowed: &[
            // A wrapped port caller keeps the memo a guard filled.
            "../access/core/src/enforcement.rs",
            // The one reader and writer: the uncached platform-standing read.
            "../access/core/src/globals.rs",
            "../access/core/src/globals_sandbox_tests.rs",
        ],
    },
    Door {
        needle: "GrantMemo",
        what: "names the grant memo type",
        allowed: &[
            "../kernel/authz/src/port.rs",
            "../kernel/authz/src/port/caller.rs",
            "../kernel/authz/src/port/grant_memo.rs",
        ],
    },
];

/// `Caller::from_parts` outside the port crate is called with the projection:
/// this must appear in the call's argument, which rustfmt may put on the next
/// line.
const PROJECTION_CALL: &str = "caller_parts(";

/// Does `line`, a non-comment line, contain `needle` other than in its own
/// definition (`fn name(`)?
fn mentions(line: &str, needle: &str) -> bool {
    let trimmed = line.trim_start();
    if trimmed.starts_with("//") {
        return false;
    }
    line.match_indices(needle)
        .any(|(at, _)| !line[..at].ends_with("fn "))
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if path.is_dir() {
            if name == "target" || name.starts_with('.') {
                continue;
            }
            rust_files(&path, out);
        } else if name.ends_with(".rs") {
            out.push(path);
        }
    }
}

/// `path` as `../<crate>/…`, and a file in a custom-apps crate as `@ca/<path in its src>`
/// (`custom_apps.rs`, the one list of those crates), the form the pins are written in.
/// `@ca/` sorts after `../`, so a pin list keeps the order `found` is sorted in.
fn relative(root: &Path, path: &Path) -> String {
    let rel = path.strip_prefix(root.join("..")).unwrap_or(path);
    crate::custom_apps::neutral(&format!("../{}", rel.display()).replace('\\', "/"))
}

/// Every `.rs` file under `crates/`, `src` and `tests` alike, but this crate's.
fn scanned_files() -> Vec<(String, String)> {
    let root = crate::guards_root();
    let mut files = Vec::new();
    rust_files(&root.join(".."), &mut files);
    assert!(
        files.len() > 100,
        "walked only {} files under {}: the scan would pass by finding nothing",
        files.len(),
        root.join("..").display()
    );
    let guards = crate::guards_dir()
        .canonicalize()
        .expect("crates/tooling/guards");
    files
        .into_iter()
        .filter(|path| {
            !path
                .canonicalize()
                .map(|p| p.starts_with(&guards))
                .unwrap_or(false)
        })
        .filter_map(|path| {
            let text = std::fs::read_to_string(&path).ok()?;
            Some((relative(&root, &path), text))
        })
        .collect()
}

#[test]
fn each_caller_door_has_exactly_its_pinned_files() {
    let files = scanned_files();
    let mut wrong = Vec::new();
    for door in DOORS {
        let mut found: Vec<&str> = files
            .iter()
            .filter(|(_, text)| text.lines().any(|line| mentions(line, door.needle)))
            .map(|(rel, _)| rel.as_str())
            .collect();
        found.sort_unstable();
        if found != door.allowed {
            wrong.push(format!(
                "  `{}` ({}):\n    pinned: {:?}\n    found:  {:?}",
                door.needle, door.what, door.allowed, found
            ));
        }
    }
    assert!(
        wrong.is_empty(),
        "\nThe files on a caller door changed:\n\n{}\n\n\
         A caller built from invented parts, or a grant memo written by hand, holds \
         whatever standing it claims. Build the request's caller with \
         `oxy_authz::Caller::from_parts(oxy_authz::caller_parts(..), authz)` (or \
         `oxy_access::Caller::of`), leave the memo to `globals` and a service's \
         standing to `oxy-authn`'s service-token path. If the new \
         site is one of those, add it to DOORS in \
         crates/tooling/guards/tests/integration/caller_has_pinned_constructors.rs with the \
         reason; if a site went away, remove it.\n",
        wrong.join("\n\n")
    );
}

/// Outside the port (`oxy_authz::port`, its files only: not the rest of
/// `oxy-authz`), the parts `from_parts` takes are the projection's.
#[test]
fn from_parts_takes_the_projection() {
    let needle = DOORS[0].needle;
    let mut bare = Vec::new();
    for (rel, text) in scanned_files() {
        if rel == "../kernel/authz/src/port.rs" || rel.starts_with("../kernel/authz/src/port/") {
            continue;
        }
        let lines: Vec<&str> = text.lines().collect();
        for (i, line) in lines.iter().enumerate() {
            if !mentions(line, needle) {
                continue;
            }
            let at = line.find(needle).expect("mentions found it");
            let call = std::iter::once(&line[at..])
                .chain(lines.iter().skip(i + 1).take(2).copied())
                .collect::<Vec<_>>()
                .join(" ");
            if !call.contains(PROJECTION_CALL) {
                bare.push(format!("  {rel}:{}: {}", i + 1, line.trim()));
            }
        }
    }
    assert!(
        bare.is_empty(),
        "\n`{needle}` outside `oxy_authz::port` must take `oxy_authz::caller_parts(..)`:\n\n{}\n",
        bare.join("\n")
    );
}
