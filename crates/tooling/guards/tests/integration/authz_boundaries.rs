//! Boundary test: authorization must not scatter again.
//!
//! ## Why a source-scanning test
//!
//! Authorization did not scatter because anyone decided to duplicate it. It scattered
//! because deciding access inline is *always the shortest path* — one `matches!` beside
//! the handler beats reaching for a guard. Nothing objected, so ~170 call sites each
//! re-decided access, and the copies drifted from their siblings.
//!
//! Unifying them once fixes today. It does not stop the next handler from taking the same
//! shortcut tomorrow — and a reviewer who does not already know the model will not catch
//! it. So the objection has to be mechanical: this test fails the build when a file
//! outside the allowlist decides authorization by hand.
//!
//! It found the first one it ran against. The manual sweeps that built this model were
//! all scoped to `server/` and never looked at `integrations/`, where the Slack OAuth
//! handlers had been hand-rolling the org-admin ring the whole time.
//!
//! ## The allowlist is the backlog, not an exemption list
//!
//! Every entry states why that file is still allowed to say this. Most are **legacy
//! terms**: the `existing_allow` half of `enforce(…, existing_allow)`, which is exactly
//! the hand-rolled check the model is being differenced against. They are supposed to
//! exist right now and are supposed to disappear when a ring stops needing its legacy
//! term — so shrinking this list is the migration, and the list going up is the signal.
//!
//! Adding an entry is deliberately annoying: you must edit this file and write down why.
//! That is the point. It converts an invisible shortcut into a reviewable act.
//!
//! ## Precision over reach
//!
//! Only shapes that are *unambiguously* a hand-rolled decision are banned. `== OrgRole::Owner`
//! is deliberately **not** banned: it matches `role: Set(OrgRole::Owner)` when creating a
//! membership and the last-owner invariant in `organizations.rs`, neither of which is a
//! ring. A test that cries wolf gets deleted, and then it protects nothing.

use std::fs;
use std::path::{Path, PathBuf};

/// A source shape that means "this file is deciding authorization by hand".
struct Banned {
    /// Literal substring. Kept literal (not a regex) so what it matches is obvious.
    needle: &'static str,
    /// The door this caller should be taking instead.
    door: &'static str,
}

const BANNED: &[Banned] = &[
    Banned {
        needle: "OrgRole::Owner | OrgRole::Admin",
        door: "this is the OrgAdmin ring. Take the `role_guards::OrgAdmin` extractor, or \
               call `authz::enforce_guard(.., Action::MemberSetRole, ..)`. Do not restate it.",
    },
    Banned {
        needle: "is_oxy_owner(",
        door: "read platform standing through `server::authz::globals` — \
               `platform_standing()` for a flag to display, or `allows(.., Action::Platform*, ..)` \
               for a decision.",
    },
    Banned {
        needle: "is_app_admin_email(",
        door: "read platform standing through `server::authz::globals` — see `is_oxy_owner`.",
    },
    Banned {
        needle: "is_oxy_app_admin(",
        door: "read platform standing through `server::authz::globals` — see `is_oxy_owner`.",
    },
    // Matches the call and a `use …::internal_orgs::internal_orgs;` alike.
    Banned {
        needle: "internal_orgs::internal_orgs",
        door: "the deployment's internal orgs (`OXY_INTERNAL_ORGS`) are configuration, not an \
               `oxy-authz` ring: whoever can publish into an internal org inherits what the list \
               grants. They are read once, behind `ctx.platform.facts`' gate \
               (`host/platform_facts/serve.rs`, `admit`). A new consumer is a new grant — decide \
               it in `oxy_authz::allows`, do not read the list beside a handler.",
    },
];

/// Files permitted to contain a banned shape, and why. Paths are relative to the workspace
/// `crates/` root and so are crate-qualified (`server/src/…`) — the walk is workspace-wide (see
/// `authorization_does_not_scatter_outside_the_allowlist`) so authz code that moves into a
/// sibling crate cannot slip past this test.
///
/// **Shrinking this list is the migration.** Before adding to it, check you are not
/// simply taking the shortcut this test exists to object to.
const ALLOWED: &[(&str, &str)] = &[
    // ---- The model, its fact loader, and the guards that enforce it. Said once, here. ----
    // `role_guards.rs` lives here too now (moved out of `oxy-app`); its `existing_allow`
    // halves — the four guards' legacy `matches!(role, Owner | Admin)` shapes — are the
    // shipped checks the model is differenced against, and are load-bearing until each ring
    // is enforced on its own. In `oxy-app` only the re-export shim remains (no banned shape).
    (
        "access/core/src/",
        "the model, the loader, the nine role guards, and their differential tests",
    ),
    // ---- Legacy terms: the `existing_allow` half of the conjunction. ----
    // These are the shipped checks the model is differenced against. They are load-bearing
    // until a ring is enforced on its own, and they are what should disappear first.
    (
        "access/core/src/oxy_owner_guard.rs",
        "defines `is_oxy_owner` (the OXY_OWNER env read `globals` wraps)",
    ),
    (
        "access/core/src/oxy_app_admin_guard.rs",
        "legacy term + the `is_oxy_app_admin` wrapper",
    ),
    (
        "access/core/src/oxy_owner_or_app_admin_guard.rs",
        "legacy term — the `is_staff` shape",
    ),
    (
        "access/core/src/platform_cap_guard.rs",
        "legacy term — the SAME `is_staff` oracle as the door guard above, passed as \
         `existing_allow` so the per-capability gate can only SUBTRACT from the reach \
         the console already had. Without it this layer would be a bare `allows`, and a \
         mis-modeled capability would silently become a hole instead of a loud 403",
    ),
    (
        "tenancy/api/src/partner_console/people.rs",
        "legacy term for the partner-console ring",
    ),
    // ---- Deliberate non-merges. Different question, not a duplicated answer. ----
    (
        // Moved, not added (C3a, 2026-11-28): `cap_org_role` was in
        // `access/core/src/caller.rs`, under the `access/core/src/` entry above, and
        // moved to the port crate so `oxy-custom-apps` and `oxy-workspace-runtime` can cap
        // a role without `oxy-access`. Its body is unchanged, and so it was again
        // when V3-f (2026-12-04) folded that crate into `oxy-authz` as `port`.
        "kernel/authz/src/port/role_cap.rs",
        "a token-ceiling transform of a role a membership row already gave, not a decision: \
         `cap_org_role`'s Admin-ceiling arm caps the set {Owner, Admin} to Admin. The needle \
         matches that set, not the OrgAdmin ring — nothing here says who may do what",
    ),
    (
        "infrastructure/app-core/src/member_authz.rs",
        "the escalation guardrail, and it reads the *target's* role, not the principal's: \
         `matches!(target_role, Owner | Admin) && actor_role != Owner` says 'making someone an \
         officer requires an Owner'. That is a role-transition invariant, not the OrgAdmin ring \
         — the needle matches the set {Owner, Admin}, not the question being asked of it",
    ),
    (
        // `oxy-api-workspaces`' since 2026-11-16 (was
        // `app/src/server/api/workspace_members.rs`).
        "tenancy/api-workspaces/src/workspace_members.rs",
        "role-*transition* invariants (actor x target x new role). `target.role >= caller.role` is \
         NOT `authorize_target_modification`: for Owner-on-Owner the former denies and the latter \
         allows, so merging them would silently change behaviour",
    ),
    (
        "@ca/host/platform_facts/",
        "the one reader of the internal orgs: `ctx.platform.facts`' gate (`serve::admit`), which \
         hands the list it checked to the build as its staff. The host op in `host.rs` takes the \
         list from the gate and never reads it",
    ),
    // ---- Surfaced, awaiting a decision. See the divergence note below. ----
    (
        "slack/api/src/oauth/callback.rs",
        "KNOWN DIVERGENCE, not an exemption: re-verifies the actor at OAuth-callback time from a \
         raw `org_members` row. Slack redirects the browser back with no Authorization header, so \
         there is no request auth context and no OrgContext — and the synthetic-Owner override \
         lives in `org_context`, not in facts. So this site cannot reproduce the ring without \
         duplicating assume-session resolution. Consequence: staff assuming an org pass \
         `start_install` (which honours the override) and then get 403 'no longer a member' here. \
         Fixing it is a security call about an OAuth flow, not a cleanup",
    ),
];

/// Collect `*.rs` files under any `<crate>/src/` beneath `dir`. Skips `target/` build output
/// and only descends source trees — NOT `tests/` (this very file lives there and holds every
/// banned literal in `BANNED`; scanning it would self-flag).
fn rust_sources(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if path.file_name().is_some_and(|n| n == "target") {
                continue;
            }
            rust_sources(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs")
            && path.components().any(|c| c.as_os_str() == "src")
        {
            out.push(path);
        }
    }
}

/// The `crates/` root, found by walking up to `Cargo.lock` ([`crate::crates_root`]).
fn crates_root() -> &'static Path {
    static ROOT: std::sync::LazyLock<PathBuf> = std::sync::LazyLock::new(crate::crates_root);
    &ROOT
}

/// `path` relative to the `crates/` root, `/`-separated — the form `ALLOWED` is written in.
fn rel_of(path: &Path) -> String {
    path.strip_prefix(crates_root())
        .unwrap()
        .to_string_lossy()
        .replace('\\', "/")
}

/// Does the `ALLOWED` entry `allowed` cover the file `rel` (relative to `crates/`)? By
/// prefix; a custom-apps entry is `@ca/<path in a crate's src>`, so it covers the file
/// whichever custom-apps crate holds it (`custom_apps.rs`, the one list of those crates).
fn entry_covers(allowed: &str, rel: &str) -> bool {
    rel.starts_with(allowed) || crate::custom_apps::neutral(rel).starts_with(allowed)
}

/// Does this file contain any banned shape?
fn holds_a_banned_shape(path: &Path) -> bool {
    fs::read_to_string(path).is_ok_and(|text| BANNED.iter().any(|b| text.contains(b.needle)))
}

/// An entry nothing under it still needs is not backlog, it is an open door: the file
/// keeps its exemption for whatever is written there next, and the list stops saying
/// what is left to migrate. So every entry must still cover a file that holds a banned
/// shape, and one that does not is removed in the change that made it unnecessary.
#[test]
fn every_allowlist_entry_still_covers_a_banned_shape() {
    let mut files = Vec::new();
    rust_sources(crates_root(), &mut files);
    let stale: Vec<&str> = ALLOWED
        .iter()
        .map(|(allowed, _)| *allowed)
        .filter(|allowed| {
            !files
                .iter()
                .any(|f| entry_covers(allowed, &rel_of(f)) && holds_a_banned_shape(f))
        })
        .collect();
    assert!(
        stale.is_empty(),
        "ALLOWED names {} entr(ies) that no longer contain any banned shape: {stale:?}. \
         Remove them — an exemption nothing needs is one the next shortcut inherits.",
        stale.len()
    );
}

/// A custom-apps entry (`@ca/…`) covers that path in every custom-apps crate, so it must
/// cover files in one crate only: a second crate holding the same path would be exempt
/// without anyone deciding it.
#[test]
fn each_custom_apps_entry_covers_one_crate() {
    let mut files = Vec::new();
    rust_sources(crates_root(), &mut files);
    for (allowed, _) in ALLOWED
        .iter()
        .filter(|(allowed, _)| allowed.starts_with(crate::custom_apps::NEUTRAL))
    {
        let crates: std::collections::BTreeSet<String> = files
            .iter()
            .map(|f| rel_of(f))
            .filter(|rel| entry_covers(allowed, rel))
            .filter_map(|rel| rel.split('/').next().map(String::from))
            .collect();
        assert_eq!(
            crates.len(),
            1,
            "ALLOWED entry {allowed} covers files in {crates:?}: a custom-apps entry exempts one \
             crate's files, so name the path of a file only one crate holds"
        );
    }
}

#[test]
fn authorization_does_not_scatter_outside_the_allowlist() {
    // Workspace-wide (it began as oxy-app only): authz enforcement is being pulled into sibling crates
    // (a future `oxy-access`), and a banned decision must be caught wherever it lands.
    let crates_root = crates_root();
    let mut files = Vec::new();
    rust_sources(crates_root, &mut files);
    // 500 is a floor, not a target: it only has to stay below the real count (~1450
    // today), so a future split that moves crates out of this workspace lowers it
    // rather than chasing it upward.
    assert!(
        files.len() > 500,
        "expected to scan every crate's src tree, found only {} files — the walk is \
         broken, and a boundary test that silently scans nothing is worse than no test",
        files.len()
    );
    // Prove the walk is workspace-wide: if it silently collapsed to one crate, extracted
    // authz code would leave the test's reach unnoticed — the exact failure this widening
    // exists to prevent. It anchored on oxy-app's `app/src/` until decompose DEL deleted
    // that crate (2026-11-25); now on the binary and the app-side authz crate, two crates
    // the walk must reach separately.
    for anchor in ["server/src/", "access/core/src/"] {
        assert!(
            files.iter().any(|f| rel_of(f).starts_with(anchor)),
            "walk did not cover crates/{anchor} — a sibling crate would escape the boundary test"
        );
    }

    let mut violations = Vec::new();
    for path in &files {
        let rel = rel_of(path);
        if ALLOWED
            .iter()
            .any(|(allowed, _)| entry_covers(allowed, &rel))
        {
            continue;
        }
        let Ok(text) = fs::read_to_string(path) else {
            continue;
        };
        for banned in BANNED {
            for (i, line) in text.lines().enumerate() {
                if line.contains(banned.needle) {
                    violations.push(format!(
                        "  crates/{rel}:{}\n    found: {}\n    instead: {}",
                        i + 1,
                        line.trim(),
                        banned.door
                    ));
                }
            }
        }
    }

    assert!(
        violations.is_empty(),
        "\n{} site(s) are deciding authorization by hand:\n\n{}\n\n\
         Authorization is stated once, in `oxy_authz::allows`. A check here is a copy, and \
         copies drift from the original — that is how the ~170-site scatter this model replaced \
         got built, one reasonable shortcut at a time.\n\n\
         If this really is a new legacy term or a genuinely different question, add it to \
         ALLOWED in crates/tooling/guards/tests/integration/authz_boundaries.rs with the reason. Writing the reason down is the \
         cost of admission.\n",
        violations.len(),
        violations.join("\n\n")
    );
}
