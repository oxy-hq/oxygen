//! Boundary test: **scope stays enforced** on the custom-app admin surface.
//!
//! ## Why a source-scanning test
//!
//! A platform grant is `(capabilities × scope)`. Capabilities are gated by a guard
//! (`platform_cap_guard`), which the type system helps with — a route either carries the
//! layer or it doesn't. Scope is different: `Resource::platform()` has no org, so no
//! guard can consult it, and enforcement is necessarily spread between one middleware
//! and a handful of handlers.
//!
//! That is precisely the shape that rots. The app console has ~20 `/{id}` routes, and a
//! twenty-first added next quarter inherits the middleware for free — but a new
//! `batch/archive` endpoint, or a new handler taking an org from its body, does not. One
//! of those forgetting is not cosmetic: `batch/delete` without a scope check lets a grant
//! bounded to one org delete apps in every other one, with no discovery step at all.
//!
//! A reviewer who doesn't already hold this invariant in their head won't catch it. So
//! the objection is mechanical: this test fails the build when a scope-bearing handler
//! stops calling its scope check.
//!
//! ## What it does NOT prove
//!
//! It reads source, not behaviour — it proves the calls are *present*, not that they are
//! correct. The behavioural half lives in `oxy-authz`'s unit tests (which pin what a
//! bounded grant may reach) and `authz_loader_differential.rs` (which proves the loader
//! reads scope from real rows). This test only stops the wiring from silently going away.

use std::fs;
use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    crate::repo_root()
}

/// Read a source file **with comment lines removed**.
///
/// Every assertion below searches for a snippet of code. A snippet is also, very often,
/// something the surrounding comment explains by name — so a plain substring check can be
/// satisfied by the prose that documents the very call it is supposed to be guarding.
///
/// That is not hypothetical. Two assertions in this file shipped that way and had to be
/// caught by mutation testing: one matched `split_by_scope`, which the comment above each
/// call names; the next matched `Cap::OperatePlatform`, named in two doc comments. Both
/// stayed green with the real call deleted. Writing the needle more precisely fixes one
/// assertion; stripping comments here fixes the whole class, so the next assertion
/// someone adds cannot reintroduce it.
///
/// Drop whole-line comments, keep everything else.
///
/// Deliberately line-based and dumb: `//` and `///` at the start of a trimmed line. The
/// failure mode this prevents is a needle that appears ONLY in prose, and prose in these
/// files is line-comments.
///
/// **Two known gaps**, both leaving prose that a needle could match:
///
/// * a **trailing** comment — `foo(); // see Cap::OperatePlatform` — keeps its whole
///   line, comment included. This is the live one: the `Cap::OperatePlatform` assertion
///   dropped its trailing paren precisely because comment-stripping made the bare name
///   code-only, and that reasoning holds for line comments but not for trailing ones.
/// * a `/* … */` block, which is not stripped either.
///
/// Neither shape exists in the scanned files today. If one appears, this is the function
/// to extend, and [`strip_comments_removes_prose_and_keeps_code`] is where the current
/// behaviour is pinned — including, deliberately, that a trailing comment survives, so
/// the gap is a recorded fact rather than an assumption.
fn strip_comments(src: &str) -> String {
    src.lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The repo-root-relative path of the custom-apps file a neutral pin (`@ca/<path in a
/// crate's src>`) names, whichever custom-apps crate holds it (`custom_apps.rs`). Panics
/// when the pin names no file, so a moved handler fails the guard instead of emptying it.
fn ca(pin: &str) -> String {
    format!(
        "crates/{}/src/{}",
        crate::custom_apps::crate_of(pin),
        &pin[crate::custom_apps::NEUTRAL.len()..]
    )
}

/// `src/lib.rs` of the custom-apps crate that holds the file `anchor` names.
fn ca_lib(anchor: &str) -> String {
    format!("crates/{}/src/lib.rs", crate::custom_apps::crate_of(anchor))
}

fn read(rel: &str) -> String {
    let path = repo_root().join(rel);
    let raw =
        fs::read_to_string(&path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()));
    strip_comments(&raw)
}

/// [`strip_comments`] must actually strip, and must not eat code.
///
/// Without this, someone simplifies `read` back to a plain `read_to_string` — every
/// assertion still passes, and the whole file quietly becomes comment-satisfiable again.
/// The protection is invisible when it works, which is exactly the kind that needs a
/// test of its own.
///
/// Tested against an INLINE fixture, not a real source file. The first version of this
/// test asserted that one particular sentence in `app_publish_tokens.rs`'s module doc had
/// been stripped — so rewording that sentence, an ordinary docs edit with no reason to
/// think about this test, would have made the assertion vacuously true and re-opened the
/// whole hole. Which is the same defect this test exists to catch, one level up: a
/// protection whose own guard can be disabled by an unrelated change.
#[test]
fn strip_comments_removes_prose_and_keeps_code() {
    let stripped = strip_comments(
        "// a line comment mentioning needle_token\n\
         /// a doc comment mentioning needle_token\n\
         let x = real_code();\n\
             // indented comment mentioning needle_token\n\
         let y = other_code(); // trailing comment\n",
    );

    assert!(
        !stripped.contains("a line comment"),
        "line comments survived stripping"
    );
    assert!(
        !stripped.contains("a doc comment"),
        "doc comments survived stripping"
    );
    assert!(
        !stripped.contains("indented comment"),
        "indented comments survived stripping — leading whitespace must be trimmed first"
    );
    assert!(
        stripped.contains("let x = real_code();") && stripped.contains("let y = other_code();"),
        "stripping ate real code"
    );
    assert_eq!(
        stripped.matches("needle_token").count(),
        0,
        "a token that appears ONLY in whole-line comments must be gone — that is the \
         entire point"
    );

    // ── CHARACTERISATION, not a requirement ──────────────────────────────────────
    // Unlike every other assertion here, a GREEN result below means the known gap is
    // still open: a trailing comment survives stripping, so a needle naming something
    // mentioned after `//` on a code line remains satisfiable by that mention. It is
    // pinned so the limit is a recorded fact rather than an assumption, and so that
    // closing the gap is a deliberate act — this test will announce it.
    //
    // If it fails, `strip_comments` got better. Invert this assertion and update the
    // gap note on that function; do not delete either.
    assert!(
        stripped.contains("// trailing comment"),
        "trailing comments are now stripped — a real improvement, but the documented gap \
         in `strip_comments` and this assertion both need updating to match"
    );
}

/// [`read`] must actually APPLY the stripping.
///
/// Testing `strip_comments` against an inline fixture proves the function works; it
/// says nothing about whether `read` still calls it. Someone simplifying `read` back to
/// a bare `read_to_string` would leave the fixture test green and silently re-open the
/// hole — the same "protection whose guard can be disabled" shape, one level down.
///
/// Asserted as a STRUCTURAL property (no line in the output begins a comment) rather
/// than against a specific sentence, so no docs edit anywhere can make it vacuous.
#[test]
fn read_applies_the_stripping() {
    let rel = ca("@ca/admin/app_publish_tokens.rs");
    let rel = rel.as_str();

    // Establish the premise before testing against it. "No output line is a comment" is
    // true by construction for a file that HAS no comments — so without this, the test
    // would quietly go vacuous the day someone strips the prose from that file, and
    // `read` could stop stripping with nothing going red. Depending on an unasserted
    // property of an unrelated file is the failure this whole file keeps re-learning.
    let raw = fs::read_to_string(repo_root().join(rel)).expect("fixture file is readable");
    assert!(
        raw.lines().any(|l| l.trim_start().starts_with("//")),
        "{rel} no longer contains line comments, so this test proves nothing about \
         whether `read` strips. Point it at a file that does."
    );

    let src = read(rel);
    let leaked: Vec<&str> = src
        .lines()
        .filter(|l| l.trim_start().starts_with("//"))
        .take(3)
        .collect();
    assert!(
        leaked.is_empty(),
        "`read` returned comment lines — it is no longer stripping, so every assertion \
         in this file is comment-satisfiable again. Leaked: {leaked:?}"
    );
    assert!(
        src.contains("pub(crate) fn router()"),
        "`read` stripped real code, not just comments"
    );
}

/// The app route trees must carry the path-based scope middleware, through the one stack.
///
/// There used to be two stacks, and that was the trap: `admin::apps::router()` under
/// `/admin`, and a parallel `/customer-apps` nest in `router/global.rs` serving the same
/// handlers. Gating only one left every route reachable unscoped by the other path. Now
/// `admin::apps::guarded` is the only place the guards are named, and the one mount
/// (`/customer-apps`) must wear it.
#[test]
fn every_app_route_tree_wears_the_stack_that_carries_the_scope_guard() {
    let stack = read(&ca("@ca/admin/apps/mod.rs"));
    assert!(
        stack.contains("app_scope_guard::enforce_app_scope"),
        "`admin::apps::guarded` no longer applies `app_scope_guard::enforce_app_scope`.\n\
         Every `/{{id}}` custom-app route under it is now reachable by a platform \
         grant bounded to a DIFFERENT org — publish, rollback, secrets, access, all \
         of it. If the guard moved, point this test at its new home; if it was \
         removed, scope is no longer enforced and that needs to be a deliberate, \
         stated decision."
    );

    let global = read(&ca_lib("@ca/admin/apps/mod.rs"));
    for mount in ["admin::apps::guarded(", "admin::apps::router("] {
        assert!(
            global.contains(mount),
            "`oxy-api-custom-apps` no longer mounts the admin app handlers through `{mount}`"
        );
    }
    assert_eq!(
        global.matches("admin::apps::guarded(").count(),
        1,
        "exactly one mount wears `admin::apps::guarded`: `/customer-apps`. A second app \
         tree with its own layers is the second stack this test exists to prevent."
    );
    let admin = read("crates/server/src/admin/mod.rs");
    assert!(
        !admin.contains("apps::router("),
        "`admin::router()` mounts the app handlers again, outside `guarded`"
    );
}

/// Every `batch_*` endpoint must fence its ids.
///
/// Batch ids arrive in the request BODY, where the path-based guard cannot see them, so
/// each one has to call `split_by_scope` itself. This is the exception most likely to be
/// forgotten by a new endpoint, and the most damaging to forget: `batch/delete` is a
/// cross-tenant delete with no discovery step.
#[test]
fn every_batch_endpoint_fences_its_ids_by_scope() {
    let src = read(&ca("@ca/admin/apps/handlers/batch.rs"));

    let mut checked = 0;
    for chunk in src.split("pub async fn ").skip(1) {
        let name = chunk
            .split(['(', '<', ' ', '\n'])
            .next()
            .unwrap_or_default()
            .to_string();
        if !name.starts_with("batch_") {
            continue;
        }
        checked += 1;
        // The body ends at the next top-level item; scanning the whole chunk is fine
        // because the next `pub async fn` starts a new one.
        let body = chunk.split("\n}\n").next().unwrap_or(chunk);
        // Match the CALL, not the name. Each of these sites carries a comment reading
        // "see `split_by_scope`", so a bare substring check passes on the comment alone
        // and the test can never fail — verified by deleting a call and watching it stay
        // green. Requiring the open paren is what makes this assertion real.
        assert!(
            body.contains("split_by_scope("),
            "`{name}` does not call `split_by_scope(..)`.\n\
             Batch ids come from the request body, so `app_scope_guard` (which reads \
             `{{id}}` from the path) cannot see them. Without the call, a grant bounded \
             to one org operates on apps in every other one — no enumeration needed, the \
             caller just posts ids."
        );
    }

    assert!(
        checked >= 4,
        "expected at least the four known batch endpoints (publish / promote-latest / \
         unpublish / delete), found {checked}. If they were renamed, update this test; if \
         they moved to another file, this test is now scanning the wrong one and proving \
         nothing."
    );
}

/// The three documented scope exceptions must each keep their check.
///
/// These are the handlers whose target org is not in the path, listed in
/// `app_scope_guard`'s module docs and in `internal-docs/roles-and-authorization.md`.
#[test]
fn the_documented_scope_exceptions_keep_their_checks() {
    // Registration is `handlers/create.rs`, the listing `handlers/read.rs`.
    let create = read(&ca("@ca/admin/apps/handlers/create.rs"));
    let listing = read(&ca("@ca/admin/apps/handlers/read.rs"));
    let oxy_access = read(&ca("@ca/admin/oxy_access.rs"));

    // #1 — registration takes its org from the body.
    assert!(
        squash(&create).contains("scope.require(req.org_id)"),
        "`create_app` no longer checks the body's `org_id` against the caller's scope. \
         A bounded grant could register an app in an org it cannot reach, then reach it \
         legitimately ever after — scope would be bypassable by creating your way in."
    );

    // #3 — the two listing routes have no single app to key on.
    assert!(
        listing.contains("fn list_apps_scoped") && listing.contains("apps::Column::OrgId.is_in"),
        "the apps registry no longer filters rows by scope; a bounded grant would see \
         every tenant's apps."
    );
    // Open paren for the same reason as `split_by_scope(` above: these files name their
    // helpers in comments, so a bare substring matches prose and asserts nothing.
    assert!(
        oxy_access.contains("scope.org_vec()"),
        "`oxy_access::list_grants` no longer filters by scope — the \"Add custom app\" \
         picker becomes a cross-tenant directory listing of every org's workspaces."
    );
}

/// Scope **write** paths must fail closed on an unreadable grant.
///
/// `scope_org_filter` deliberately collapses `Err` to "don't filter" — right for a
/// listing, catastrophic for `batch/delete`, where it would turn one transient `DbErr`
/// into a cross-tenant delete. The batch path takes the reach the console's door
/// recorded (`AdminScope`), which fails closed before the handler runs: an unreadable
/// grant records no scope, and the extractor answers 500 rather than reading as
/// unbounded (`admin_scope::from_extensions`). This pins that it keeps taking it, and
/// that neither lenient helper creeps back in: they are one autocomplete away, and the
/// failure is silent.
#[test]
fn scope_write_paths_use_the_fallible_helper() {
    let src = read(&ca("@ca/admin/apps/handlers/batch.rs"));

    // `deny_out_of_scope` moved to the shared `admin::scope` module when the org and
    // workspace handlers needed it too — a third copy would have been the wrong answer.
    // Its fail-closed behaviour is pinned by
    // `the_admin_scope_fence_refuses_rather_than_allowing`; what remains here is the
    // batch path, which is app-registry-shaped and stays local.
    for func in ["split_by_scope"] {
        let body = src
            .split(&format!("async fn {func}("))
            .nth(1)
            .unwrap_or_else(|| panic!("`{func}` not found — did it move or get renamed?"))
            .split("\n}\n")
            .next()
            .unwrap_or_default();
        let signature = src
            .split(&format!("async fn {func}("))
            .nth(1)
            .and_then(|rest| rest.split(')').next())
            .unwrap_or_default();
        assert!(
            signature.contains("scope: &AdminScope"),
            "`{func}` no longer takes the door's `AdminScope`.\n\
             It is a WRITE path: an unreadable grant must refuse, not fall back to \
             \"unbounded\", and the door's scope is what refuses it."
        );
        assert!(
            !body.contains("scope_org_filter(") && !body.contains("scope_org_filter_checked("),
            "`{func}` reads the grant itself again. Take the door's `AdminScope`: the \
             lenient `scope_org_filter` is for listings only, and a transient DbErr through \
             it silently removes the scope fence."
        );
    }
}

/// Staff CI publish tokens are owned by their minter.
///
/// `Cap::ManageApps` is held by App Operators, so an unfiltered list plus an
/// id-addressed revoke would let a grant bounded to one tenant revoke every Oxy
/// engineer's CI token — cross-operator DoS with no boundary.
#[test]
fn publish_tokens_are_fenced_to_their_minter() {
    let src = read(&ca("@ca/admin/app_publish_tokens.rs"));
    assert!(
        src.contains("Column::CreatedBy.eq(actor.id)"),
        "`list_tokens` no longer filters to the caller's own tokens — every App \
         Operator can enumerate the whole staff token estate."
    );
    assert!(
        src.contains("token.created_by != Some(actor.id)"),
        "`revoke_token` no longer checks ownership — any holder of `manage_apps` can \
         revoke any Oxy engineer's CI publish token."
    );
    // The BARE name, no trailing paren. `read` has already dropped the two doc comments
    // that mention this capability in prose, so every remaining occurrence is code —
    // the paren was buying nothing and cost robustness: if the call ever wraps, rustfmt
    // puts `oxy_authz::Cap::OperatePlatform,` on its own line and the paren no longer
    // follows the name. Comment-stripping is what lets the needle be both short and
    // code-only, which was the point of adding it.
    assert!(
        src.contains("Cap::OperatePlatform"),
        "the cross-admin token view is no longer gated on `OperatePlatform` — with the \
         call gone, either nobody gets the shared view or everybody does, depending on \
         what replaced it."
    );
}

/// Files searched for a handler body although they mount no router of their own:
/// the org logo trio, and `transfer_org`, which left the workspaces section when
/// the one-per-org index gave it a coded refusal and that file went over the size
/// limit (the workspaces section still mounts its route).
/// `body` with every whitespace character removed, so a needle survives rustfmt
/// breaking a method chain across lines (`scope\n    .require(org_id)`).
fn squash(body: &str) -> String {
    body.chars().filter(|c| !c.is_whitespace()).collect()
}

/// Where a handler body checks the gate-resolved `AdminScope`, if it does: a
/// `scope.require*` call, or one of the named wrappers that take the scope
/// (`require_org(&scope, ..)`, airway's `deny_out_of_scope_for_workspace`). Since
/// the scope moved to the staff gate (2026-12-04) a handler can no longer call a
/// fence that reads the grant itself, so the needle is the extractor's own check.
fn scope_fence(body: &str) -> Option<usize> {
    let body = squash(body);
    ["scope.require", "require_org(&scope", "deny_out_of_scope"]
        .iter()
        .filter_map(|needle| body.find(needle))
        .min()
}

const DELEGATES: &[&str] = &[
    "crates/tenancy/api/src/org_logo.rs",
    "crates/tenancy/api/src/admin/workspace_transfer.rs",
    // The org section's handlers, beside its router in `admin/orgs.rs`.
    "crates/tenancy/api/src/admin/orgs/detail.rs",
    "crates/tenancy/api/src/admin/orgs/manage.rs",
    "crates/tenancy/api/src/admin/orgs/roles.rs",
    // The user directory's membership writes, beside its router in
    // `admin/users_admin.rs`: `/users/{user_id}/org-memberships/{org_id}`.
    "crates/identity/api/src/admin/users_admin/memberships.rs",
];

/// Every org-scoped route on the admin surface must resolve to a fenced handler.
///
/// Derived from the MERGE LIST, not from a hardcoded pair of routers. The previous
/// version derived handlers from each router — which was the right unit one level down,
/// and then re-introduced the hardcoded list one level up, naming `orgs_admin` and
/// `workspaces_admin` only. That is precisely why `org_subdomains` was invisible: a
/// second router merged on the SAME capability (`PlatformOrgs`), owning an
/// `/orgs/{org_id}` write that could disable another tenant's subdomain, and never part
/// of any sweep. `admin::metrics` was the same story on `PlatformOperate`.
///
/// `staff_surface` names every router and its gate, and is as parseable as the
/// `.route(` blocks already are. Enumerating from there means a fifth router fails on
/// the day it is merged rather than the day someone greps.
#[test]
fn every_org_scoped_route_resolves_to_a_fenced_handler() {
    let admin_mod = read("crates/server/src/admin/mod.rs");
    let merge_block = admin_mod
        .split("let staff_surface =")
        .nth(1)
        .expect("staff_surface not found in admin/mod.rs")
        .split(";\n")
        .next()
        .unwrap_or_default();

    // `x::router()` for every merged module, minus the owner-strict ones: those are
    // reachable only by the Global Owner, who is unbounded by definition.
    // (`app_admins` is no longer in the block: `oxy-api-admin`'s section since
    // 2026-11-20. It keys on `{id}`, not an org, and is row-fenced by
    // `may_delegate`, pinned by `the_grant_table_is_capability_gated_..`.
    // The name stays listed so a router that moves back is still skipped.
    // `billing`, the other owner-strict router, was removed with billing.)
    let owner_strict = ["app_admins"];
    let mut routers: Vec<String> = Vec::new();
    for piece in merge_block.split("::router()").take(32) {
        if let Some(name) = piece.rsplit(['(', ' ', '.', '\n']).next() {
            let name = name.trim();
            if !name.is_empty() && !owner_strict.contains(&name) && name != "routes" {
                routers.push(name.to_string());
            }
        }
    }

    // Sections that arrive through `SurfaceSeams::admin` are merged into the
    // staff surface at boot, not named in it, so the parse above cannot see them.
    // Listed here — and REQUIRED, unlike the parsed ones: each must exist, its
    // router must parse, and it must mount at least one org- or workspace-keyed
    // route. A section that moved again, or whose router this parse stopped
    // reading, would otherwise drop out of this check with every test green,
    // which for `delete_org` is exactly the hole this test was written to close.
    //
    // Every extracted section whose org-keyed handlers spell the fence in their
    // own body is here. `oxy-api-airway`'s section is a directory and is pinned by
    // `scoped_admin_writes_fence_before_touching_the_database`. Behind this per-handler
    // check is the structural one: `admin_scope::fence_path_ids` refuses an
    // out-of-scope `{org_id}` / `{workspace_id}` on every staff route before any
    // handler runs (`the_staff_surface_fences_path_ids_at_the_gate`).
    let extracted_sections = [
        "crates/tenancy/api/src/admin/orgs.rs",
        "crates/tenancy/api/src/admin/workspaces.rs",
        // An org's subdomain toggle (admin split, PR 1): the `/orgs/{org_id}`
        // write this test's header names, not swept again until now.
        "crates/tenancy/api/src/admin/org_subdomains.rs",
        // Admin → Metrics' per-org LLM cost (admin split, PR 1).
        "crates/observability/api/src/admin/metrics.rs",
        // The data-plane provisioning shims (admin split, PR 4). While they sat
        // in `oxy-app` the parse named them but never read them: their router
        // is `fn router<S>()`, which the `fn router()` split did not match.
        "crates/data-plane/api/src/admin/oltp.rs",
        "crates/data-plane/api/src/admin/airhouse.rs",
        // The user directory (admin split, PR 5): parsed out of
        // `staff_surface` until it moved, now required here. Its membership
        // writes are `/users/{user_id}/org-memberships/{org_id}`.
        "crates/identity/api/src/admin/users_admin.rs",
        // The platform audit log (admin split, 2026-11-20): parsed out of
        // `staff_surface` until it moved, now required here. Its chain and
        // anchor verifiers are `/audit/{verify,anchor}/{org_id}`.
        "crates/access/api/src/audit.rs",
    ];
    for file in extracted_sections {
        assert!(
            repo_root().join(file).exists(),
            "{file} moved — point this test at the admin section's new home"
        );
    }
    // The floor counts the parsed staff-surface routers AND the extracted
    // sections: both are what this sweep covers, and the admin split moves
    // routers from the first to the second. The extracted ones are each
    // required below, so they cannot pad it with files it never reads.
    assert!(
        routers.len() + extracted_sections.len() >= 8,
        "parsed only {} routers from staff_surface (plus {} extracted sections) — the \
         merge block's shape changed and this test is now scanning almost nothing. Fix \
         the parse before trusting a pass.",
        routers.len(),
        extracted_sections.len()
    );
    // Handlers can live outside their router's file (the logo trio, and `org_logo` is
    // reached through the org section), so search the admin tree plus its delegates.
    // `DELEGATES` are the files that hold a handler but mount no router.
    let in_tree: Vec<String> = routers
        .iter()
        .map(|r| format!("crates/server/src/admin/{r}.rs"))
        .filter(|p| repo_root().join(p).exists())
        .collect();
    let router_files: Vec<String> = in_tree
        .iter()
        .cloned()
        .chain(extracted_sections.iter().map(|f| f.to_string()))
        .collect();
    let bodies: String = router_files
        .iter()
        .map(String::as_str)
        .chain(DELEGATES.iter().copied())
        .map(read)
        .collect::<Vec<_>>()
        .join("\n");

    // How many router files this sweep actually read a router out of: the
    // floor above counts names, this counts what was scanned. Both are 8, at
    // their floors, since 2026-11-21: `staff_surface` names no router of its
    // own once the route-role table (`routing`, no org-keyed route) moved to
    // `oxy-api-admin`, so every name and file counted is an extracted section.
    let mut swept = 0;
    for file in &router_files {
        let src = read(file);
        let required = extracted_sections.contains(&file.as_str());
        // Generic too: `fn router<S>()` is how a shim generic over the state
        // spells it, and a `fn router()`-only split skipped both such files.
        let Some(router) = ["fn router()", "fn router<S>()"]
            .iter()
            .find_map(|sig| src.split(sig).nth(1))
        else {
            assert!(
                !required,
                "{file} has no `fn router()` / `fn router<S>()` this test can parse — \
                 the admin section is mounted but nothing sweeps it"
            );
            continue;
        };
        swept += 1;
        let router = router.split("\n}\n").next().unwrap_or_default();
        let mut scoped_routes = 0;

        // Per `.route(..)` CHUNK, not per line: the `/orgs/{org_id}/logo` mount spans
        // four lines (path on one, three handlers after), so a line-wise scan missed it
        // and passed a mutation that unfenced the upload handler.
        for chunk in router.split(".route(").skip(1) {
            let chunk = chunk.split("\n        )").next().unwrap_or(chunk);
            if !chunk.contains("{org_id}") && !chunk.contains("{workspace_id}") {
                continue;
            }
            scoped_routes += 1;
            for verb in ["get(", "post(", "patch(", "delete(", "put("] {
                for piece in chunk.split(verb).skip(1) {
                    let name = piece
                        .split([')', ',', '.', '\n'])
                        .next()
                        .unwrap_or_default()
                        .rsplit("::")
                        .next()
                        .unwrap_or_default()
                        .trim();
                    if name.is_empty() || name.starts_with('|') {
                        continue;
                    }
                    // The router's own file first, then the shared search space:
                    // two sections can each define a handler of the same name
                    // (`oltp::provision`, `airhouse::provision`), and the first
                    // match in the joined text would answer for both.
                    let fn_body = |text: &str| {
                        text.split(&format!("fn {name}("))
                            .nth(1)
                            .map(|b| b.split("\n}\n").next().unwrap_or_default().to_string())
                    };
                    let Some(body) = fn_body(&src).or_else(|| fn_body(&bodies)) else {
                        panic!(
                            "`{name}` is mounted on an org-scoped route in {file} but is not \
                             in this test's search space. A handler this test cannot see is \
                             a handler nothing pins."
                        );
                    };
                    assert!(
                        scope_fence(&body).is_some(),
                        "`{name}` is mounted on an org-scoped route in {file} and does not \
                         fence. A bounded grant reaches every other tenant through it."
                    );
                }
            }
        }
        assert!(
            !required || scoped_routes > 0,
            "{file} is listed as an org-scoped admin section but this parse found no \
             `{{org_id}}` / `{{workspace_id}}` route in its router — the sweep is reading \
             nothing there"
        );
    }
    assert!(
        swept >= 8,
        "read a router out of only {swept} files — the sweep is scanning almost nothing"
    );
}

/// Every scoped admin WRITE must fence before it touches the database.
///
/// `platform_cap_guard` cannot do this: it decides on `Resource::platform()`, which has
/// no org, so a **bounded** grant passes every capability gate on the console and the
/// handler is the only thing left. That has now been got wrong three times — the app
/// registry, org membership, and org/workspace administration, where
/// `DELETE /admin/orgs/{any}` ran completely unfenced.
///
/// Each fix shipped without a pin, and the last round's blocker was found only because a
/// reviewer ran `grep -c platform_reaches` by hand. This is that grep, mechanised.
///
/// The `before db.begin(` ordering matters as much as the presence: a fence after the
/// transaction opens still refuses, but it has already done work on a tenant the caller
/// cannot reach.
#[test]
fn scoped_admin_writes_fence_before_touching_the_database() {
    // (file, handler, whether the fence must precede a transaction)
    let sites: &[(&str, &[&str])] = &[
        (
            "crates/identity/api/src/admin/users_admin/memberships.rs",
            &["add_to_org", "update_role", "remove_from_org"],
        ),
        (
            // The most destructive verbs on the console. `delete_org` had no lookup at
            // all — it went straight to `delete_by_id`.
            "crates/tenancy/api/src/admin/orgs/manage.rs",
            &["delete_org", "rename_org", "transfer_ownership"],
        ),
        (
            "crates/tenancy/api/src/admin/orgs/detail.rs",
            &["get_org_detail"],
        ),
        (
            // Every role the org hands out, person by person: a read as wide as
            // the detail's, so fenced as the detail is.
            "crates/tenancy/api/src/admin/orgs/roles.rs",
            &["get_org_roles"],
        ),
        (
            "crates/tenancy/api/src/admin/workspaces.rs",
            &[
                "delete_workspace",
                "update_workspace",
                "get_workspace_detail",
            ],
        ),
        (
            "crates/tenancy/api/src/admin/workspace_transfer.rs",
            &["transfer_org"],
        ),
        (
            // Named explicitly because the router sweep above cannot see this
            // one: it was a DIRECTORY module (`airway_config/mod.rs` +
            // `handlers.rs`), and since 2026-11-11 it is `oxy-api-airway`'s
            // `admin` module, mounted through the admin seam. That blindness is
            // exactly how these two shipped unfenced: a bounded grant could
            // `PUT /admin/airway/config/{kind}/workspaces/{any}` and pin another
            // tenant's pipelines to a policy that halts them.
            //
            // Widening the sweep to directories is the better fix and is a
            // bigger change than this one: the other three would come with it,
            // their handlers live in sub-modules the sweep's search space does
            // not reach, and its route-chunk parse assumes one indent level. So
            // this list carries the airway section, and the gap is written
            // down rather than left to be rediscovered.
            "crates/agentic/airway-api/src/admin/handlers.rs",
            &["put_workspace_override", "delete_workspace_override"],
        ),
        (
            // The OLTP console. The handlers themselves are in `oxy-oltp`,
            // which cannot import the fence — so this file is a shim whose
            // whole purpose is to hold it (`oxy-api-tenancy` since the admin
            // split, PR 4). Unfenced, a
            // bounded grant reached `POST …/credentials` (a write DSN for any
            // tenant) and `DELETE …/oltp`, which destroys the database.
            //
            // `list_tenants` is absent deliberately: it is not org-keyed and
            // FILTERS by scope rather than refusing, which is the read-path
            // answer everywhere else on this console.
            "crates/data-plane/api/src/admin/oltp.rs",
            &[
                "get_status",
                // Opens a session to the tenant's database: it names the host
                // and what the server said, for an org the caller may not reach.
                "test_connection",
                "provision",
                "set_visibility",
                "deprovision",
                // The per-writer sibling of `deprovision`. Listed because this
                // is where a reviewer looks for the destructive verbs, and the
                // two are one path segment apart while differing by the entire
                // tenant — the narrow one being absent here is exactly how it
                // would come to be read as the safe one.
                "deprovision_writer",
                "credentials",
                // The staging branch. `reset_branch` discards every app's
                // staging data in the org; `get_branch` names those apps and
                // the branch's endpoint.
                "get_branch",
                "reset_branch",
                // The confinement audit opens a session as the tenant's
                // OWNER; a rotation re-mints one writer's password.
                "audit",
                "rotate_role",
                // Runs DDL as the tenant's OWNER.
                "apply",
            ],
        ),
        (
            // The Airhouse console, same shape as OLTP's: handlers in a crate
            // that cannot read `app_admins`, routes and fence here. Workspace-keyed, so the
            // fence is `deny_out_of_scope_opt` — the needle below matches both.
            //
            // `list_fleet` is absent deliberately: it FILTERS by scope rather
            // than refusing, which is the read-path answer on this console.
            "crates/data-plane/api/src/admin/airhouse.rs",
            &["provision"],
        ),
    ];

    for (file, handlers) in sites {
        let src = read(file);
        for handler in *handlers {
            let body = src
                .split(&format!("pub async fn {handler}("))
                .nth(1)
                .unwrap_or_else(|| panic!("`{handler}` not found in {file} — renamed or moved?"))
                .split("\n}\n")
                .next()
                .unwrap_or_default();

            // `read` has already stripped the comments that could otherwise satisfy it.
            let body = squash(body);
            let fence = scope_fence(&body).unwrap_or_else(|| {
                panic!(
                    "`{handler}` ({file}) does not check its `AdminScope`.\n\
                     The capability guard cannot fence this — it decides on a resource with \
                     no org — so a grant bounded to one tenant reaches every other one here."
                )
            });

            // If the handler opens a transaction, the fence must come first.
            if let Some(begin) = body.find("db.begin()") {
                assert!(
                    fence < begin,
                    "`{handler}` ({file}) fences AFTER opening its transaction. It still \
                     refuses, but it has already done work against a tenant the caller \
                     cannot reach."
                );
            }
        }
    }
}

/// The shared fence must fail closed, and must not leak existence — **per function**.
///
/// File-wide needles were the bug here. `scope.rs` holds two functions and each
/// contributes a `NOT_FOUND` and an `INTERNAL_SERVER_ERROR`, so deleting
/// `deny_out_of_scope_opt`'s null-org refusal — reverting exactly the escape that arm
/// exists to close, since `Ok(_) => Ok(())` would then swallow it — left both file-wide
/// assertions green on the *other* function's copies. The router test didn't catch it
/// either: it asserts the call is present, and the call would still be there.
///
/// Same defect as rounds 3, 4 and 7, in its fourth costume: a needle satisfiable by
/// something other than the thing it names. Scoping to one function body is the
/// instrument this file already uses elsewhere.
///
/// The 500 now lives in ONE place. The fences and `list_scope` used to read the grant
/// two ways — the fences straight from `globals`, the listing through the loader and
/// the model — which agreed only by coincidence of a shared cache. They now share
/// `caller_scope`, so the fail-closed guarantee is pinned in two halves that must both
/// hold: the reader turns an unreadable grant into a 500 (and into nothing else), and
/// every caller hands that 500 on with `?` rather than absorbing it.
#[test]
fn the_admin_scope_fence_refuses_rather_than_allowing() {
    let src = read("crates/access/core/src/staff/scope.rs");

    let body_of = |name: &str| -> &str {
        src.split(&format!("async fn {name}("))
            .nth(1)
            .unwrap_or_else(|| panic!("`{name}` not found in admin::scope"))
            .split("\n}\n")
            .next()
            .unwrap_or_default()
    };

    // One reader. A second read of the grant is how the fence and the listing could
    // drift apart again, each still passing its own needles below.
    assert!(
        !src.contains("platform_grant_checked"),
        "admin::scope reads the grant table directly again. Every fence and the listing \
         must take scope from `caller_scope` (the loader + `PrincipalFacts::platform_scope`), \
         or a row by id and a row in a listing can be judged by two readings of one grant."
    );
    assert_eq!(
        src.matches("load_platform_facts(").count(),
        1,
        "admin::scope should load platform facts in exactly one place, `caller_scope`"
    );

    // The reader: an unreadable grant is a 500, never an answer. `Scope::All` would
    // read unknown as unbounded; `Ok(None)` would read it as "no standing", which a
    // fence lets through.
    let reader = body_of("caller_scope");
    assert!(
        reader.contains("StatusCode::INTERNAL_SERVER_ERROR"),
        "`caller_scope` no longer refuses on an unreadable grant — one transient DbErr \
         would hand out tenant Owner, or drop a tenant"
    );
    assert!(
        !reader.contains("Scope::All") && !reader.contains("Ok(None)"),
        "`caller_scope` invents an answer it did not read — an unreadable grant must be \
         a 500, not unbounded and not \"no standing\""
    );

    // Every caller propagates the reader's refusal.
    for name in ["deny_out_of_scope", "deny_out_of_scope_opt", "list_scope"] {
        let calls: Vec<String> = body_of(name)
            .split("caller_scope(")
            .skip(1)
            .map(|rest| {
                rest.split(['{', ';'])
                    .next()
                    .unwrap_or_default()
                    .chars()
                    .filter(|c| !c.is_whitespace())
                    .collect()
            })
            .collect();
        assert!(
            !calls.is_empty() && calls.iter().all(|call| call.ends_with(".await?")),
            "`{name}` no longer hands `caller_scope`'s refusal on with `.await?` — an \
             unreadable grant there would be absorbed instead of refusing with 500"
        );
    }

    for name in ["deny_out_of_scope", "deny_out_of_scope_opt"] {
        let body = body_of(name);
        assert!(
            body.contains("StatusCode::NOT_FOUND"),
            "`{name}` no longer answers out-of-scope with 404"
        );
        assert!(
            !body.contains("StatusCode::FORBIDDEN"),
            "`{name}` returns 403 — 403 confirms the org exists, so a bounded operator \
             can map the tenant directory by probing ids"
        );
    }

    // The specific arm, not just "a NOT_FOUND somewhere in the function": a null org is
    // by definition not in `Scope::Orgs(..)`, and without this arm the catch-all
    // `Ok(_) => Ok(())` turns an org-less workspace into a hole for every bounded grant.
    assert!(
        body_of("deny_out_of_scope_opt").contains("Scope::Orgs(_)"),
        "`deny_out_of_scope_opt` no longer refuses a NULL org for a bounded grant. The \
         call sites still call it, so nothing else in this suite will notice."
    );
}

/// Scope denials must be indistinguishable from "no such app".
///
/// A 403 confirms the app exists, which lets a bounded operator enumerate the registry
/// one uuid at a time — the guard would fence the data and leak the index.
#[test]
fn out_of_scope_reads_are_not_found_rather_than_forbidden() {
    let guard = read("crates/access/core/src/app_scope_guard.rs");
    assert!(
        guard.contains("StatusCode::NOT_FOUND"),
        "`app_scope_guard` no longer answers out-of-scope requests with 404"
    );
    assert!(
        !guard.contains("StatusCode::FORBIDDEN"),
        "`app_scope_guard` returns 403 somewhere. A scope denial must be a 404: 403 \
         confirms the app exists, so a bounded operator can map the whole registry by \
         probing ids."
    );
}

/// Every failure inside the guard must REFUSE, never pass through unscoped.
///
/// The guard has two ways to fail on one root cause — the pool not handing back a
/// connection, and the app lookup erroring. They are the same outage; which one a
/// request hits is timing. For a while these disagreed: the pool arm deferred
/// ("the handler needs the same connection and will fail honestly") while the query arm
/// refused. That reasoning outsources the fence's safety to every handler behind it,
/// including ones not written yet, and it meant a DB blip either refused or admitted an
/// unscoped request depending on where the pool gave out.
///
/// Counted from both directions, because one direction alone misses the case that
/// matters. `refusals >= 2` goes red if either existing arm reverts to a pass-through —
/// but a THIRD failure arm added later as a pass-through leaves it green, which is
/// precisely the shape this test exists to catch. So the pass-throughs are pinned to an
/// exact count too: adding one fails loudly and points at the list to update.
#[test]
fn every_failure_arm_in_the_scope_guard_refuses() {
    let guard = read("crates/access/core/src/app_scope_guard.rs");

    let refusals = guard.matches("StatusCode::INTERNAL_SERVER_ERROR").count();
    assert!(
        refusals >= 2,
        "expected both failure arms (no connection, and an errored app lookup) to refuse \
         with 500; found {refusals}. A failure that passes through hands an UNSCOPED \
         request to a handler that trusts this layer to have fenced it."
    );

    // The three legitimate "nothing to check" exits — unauthenticated (the outer auth
    // layer owns that verdict), no `{id}` in the matched path, and no such app — plus
    // the success tail. Every one of those is a request going through UNFENCED for a
    // reason that has been argued; a fifth is one that hasn't.
    let pass_throughs = count_pass_throughs(&guard);
    assert_eq!(
        pass_throughs, 4,
        "the number of unfenced exits from `app_scope_guard` changed (expected 4: \
         unauthenticated, no path id, no such app, and the success tail). If you added a \
         pass-through, say why it is safe here and update this count; if you removed \
         one, update it too — this number is the list of ways a request leaves this \
         layer without being scoped.\n\
         \n\
         If you just RENAMED the request binding, that is this test's blind spot rather \
         than a real change: it counts the literal `Ok(next.run(request).await)`. Update \
         `count_pass_throughs`."
    );
}

/// Counts the ways a request leaves a guard without a verdict.
///
/// Matches the literal call shape, so renaming the request binding (`request` → `req`)
/// makes this read zero and the callers fail. That is the right direction — loud, not
/// silent — but the failure looks like "you added exits" rather than "you renamed a
/// variable", so both call sites say so in their message.
fn count_pass_throughs(src: &str) -> usize {
    src.matches("Ok(next.run(request).await)").count()
}

/// `platform_cap_guard` must refuse when standing is unreadable, not fall back.
///
/// This guard's fail direction MOVED in this branch: it used to defer to the legacy
/// oracle (`is_oxy_owner || is_oxy_app_admin`), which was safe while that oracle answered
/// the same question the guard asks. It stopped being safe when `app_admins` gained App
/// Operator rows — the oracle became strictly broader than the model, so deferring
/// promoted an App Operator to every console section. Reverting that one line went green
/// across the whole suite, because nothing pinned it. This is that pin.
///
/// Counted in both directions for the same reason as the scope guard: a refusal that
/// reverts shows up as a missing 500, and a NEW unfenced exit shows up in the count.
#[test]
fn the_capability_guard_refuses_on_unreadable_standing() {
    let guard = read("crates/access/core/src/platform_cap_guard.rs");

    assert!(
        guard.contains("StatusCode::INTERNAL_SERVER_ERROR"),
        "`platform_cap_guard` no longer refuses when platform standing is unreadable. \
         If it fell back to the legacy oracle, that oracle is true for App Operators \
         too — so an unreadable standing would GRANT `PlatformOrgs`, `PlatformOperate` \
         and every other section, and internal jobs / compiles / the explorer have no \
         second gate behind this layer."
    );

    let pass_throughs = count_pass_throughs(&guard);
    assert_eq!(
        pass_throughs, 2,
        "the number of unfenced exits from `platform_cap_guard` changed (expected 2: \
         the Global Owner short-circuit, whose standing is an env read no outage may \
         revoke, and the success tail). A third exit needs to argue for itself here.\n\
         \n\
         If you just RENAMED the request binding, see `count_pass_throughs` — that is \
         this test's blind spot, not a real change."
    );
}

/// The grant table is capability-gated, and every handler on it carries the row fence.
///
/// The capability gate alone is not the control: it answers "may you administer grants",
/// which a bounded Global Admin passes, and says nothing about *which* rows. Losing the
/// per-handler `may_delegate` call restores exactly the escalation the owner-only guard
/// existed to prevent — one Global Admin re-scoping themselves to every tenant.
///
/// The unit tests in `admin/mod.rs` cannot see this. They build their own router and
/// mount their own probe, so they prove the middleware works and nothing about what
/// ships; that fixture asserted `app_admins` was owner-strict for one release after it
/// stopped being mounted that way, and passed the whole time.
#[test]
fn the_grant_table_is_capability_gated_and_every_handler_is_row_fenced() {
    // `oxy-api-admin`'s section since the admin split (2026-11-20): `oxy-app`'s
    // `extracted_sections` wraps it in the capability the section names, so the
    // capability is read off the one `AdminSection` literal that mounts it. Per
    // literal, not file-wide: the crate hands over several sections, and a
    // file-wide needle would be satisfied by any other one behind the same gate.
    let sections_src = read("crates/access/api/src/lib.rs");
    let mounts: Vec<&str> = sections_src
        .split("AdminSection {")
        .skip(1)
        .map(|s| s.split('}').next().unwrap_or_default())
        .filter(|s| s.contains("app_admins::router()"))
        .collect();
    assert_eq!(
        mounts.len(),
        1,
        "app_admins must be mounted by exactly one `AdminSection` in oxy-api-admin's \
         `admin_sections`; found {}",
        mounts.len()
    );
    assert!(
        mounts[0].contains("capability: Action::PlatformGrants"),
        "app_admins must mount under `Action::PlatformGrants`; found `{}`",
        mounts[0]
    );
    // And that section reaches the served router: the composition root chains
    // the crate's sections onto the admin seam, and `admin::router` no longer
    // mounts its own copy beside it.
    assert!(
        read("crates/server/src/lib.rs").contains(".chain(oxy_api_admin::admin_sections())"),
        "oxy-server no longer chains oxy-api-admin's sections onto the admin seam"
    );
    assert!(
        !read("crates/server/src/admin/mod.rs").contains("app_admins::router()"),
        "`admin::router` mounts the grant table again, beside its oxy-api-admin section"
    );

    let src = read("crates/access/api/src/app_admins.rs");
    let body_of = |name: &str| -> &str {
        src.split(&format!("pub async fn {name}("))
            .nth(1)
            .unwrap_or_else(|| panic!("`{name}` not found in app_admins"))
            .split("\n}\n")
            .next()
            .unwrap_or_default()
    };

    // Per function, not file-wide: `app_admins.rs` has three handlers and a file-wide
    // needle is satisfied by any one of them. That is the defect this suite has now
    // found four times.
    //
    // The create path lives in `app_admin_write.rs`, which holds only that path: the
    // handler parses, `write_grant` authorizes the incoming pair, and
    // `lock_and_authorize_existing` authorizes the row being overwritten. Each is read
    // as its own function.
    let write = read("crates/access/api/src/app_admin_write.rs");
    let write_fn = |name: &str| -> String {
        write
            .split(&format!("fn {name}("))
            .nth(1)
            .unwrap_or_else(|| panic!("`{name}` not found in app_admin_write"))
            .split("\n}\n")
            .next()
            .unwrap_or_default()
            .to_string()
    };
    let write_grant = write_fn("write_grant");
    let overwritten = write_fn("lock_and_authorize_existing");
    assert!(
        body_of("create_app_admin").contains("write_grant("),
        "`create_app_admin` no longer routes through `write_grant`, which holds the \
         delegation bound"
    );
    assert!(
        overwritten.contains("delegatable("),
        "`lock_and_authorize_existing` overwrites the grant table without asking the \
         delegation bound — a Global Admin can re-role a peer"
    );
    assert!(
        overwritten.contains("delegation::refuse"),
        "`lock_and_authorize_existing` computes a verdict but never refuses on it"
    );
    assert!(
        write_grant.contains("may_delegate(") && write_grant.contains("delegation::refuse"),
        "`write_grant` writes the incoming (role, scope) without asking the delegation \
         bound, or computes a verdict and never refuses on it"
    );
    assert!(
        body_of("delete_app_admin").contains("delegatable("),
        "`delete_app_admin` writes the grant table without asking the delegation bound — a \
         Global Admin can revoke a peer"
    );
    assert!(
        body_of("delete_app_admin").contains("delegation::refuse"),
        "`delete_app_admin` computes a verdict but never refuses on it"
    );
    // `delegatable` is a spelling; this is the assertion that it still routes to the
    // model rather than having grown a local opinion about who out-ranks whom. It lives
    // beside the stored grant shape in `oxy-access` since the admin split's PR 3.
    let grant = read("crates/access/core/src/staff/stored_grant.rs");
    assert!(
        grant
            .split("fn delegatable(")
            .nth(1)
            .is_some_and(|b| b.contains("may_delegate(facts")),
        "`delegatable` no longer defers to `oxy_authz::may_delegate` — the bound is now \
         restated in the handler layer, which is the scatter this model ended"
    );

    // The upsert authorizes TWO pairs: the values being written, and the grant being
    // overwritten. Checking only the first lets a Global Admin demote a peer by POSTing
    // an admissible role over their row. Two call sites is the observable difference.
    assert!(
        write_grant.matches("delegation::refuse").count()
            + overwritten.matches("delegation::refuse").count()
            >= 2,
        "the create path refuses only once — an upsert that replaces an existing \
         grant must authorize the row it destroys as well as the one it writes"
    );

    // Revoke has no caller-supplied (role, scope), so reading the target row IS the
    // check. A delete_by_id that never loads the row cannot have made one.
    let delete = body_of("delete_app_admin");
    assert!(
        delete.find("find_by_id").is_some_and(|read_at| delete
            .find("delete_by_id")
            .is_some_and(|del_at| read_at < del_at)),
        "`delete_app_admin` must read the target grant BEFORE deleting it — the row's \
         own (role, scope) is the only thing there is to authorize against"
    );

    // Both writes are audited, in-transaction. A grant is the authority to reach other
    // tenants; "who made this person staff" must not answer "check the logs".
    assert!(
        write_fn("record_change").contains("audit::record_in_txn"),
        "the create path does not record an in-transaction audit row — a best-effort or \
         absent one means the grant can change with nothing recording it"
    );
    assert!(
        body_of("delete_app_admin").contains("audit::record_in_txn"),
        "`delete_app_admin` does not record an in-transaction audit row — a best-effort or \
         absent one means the grant can change with nothing recording it"
    );
}

/// An unnameable stored role denies everyone EXCEPT the Global Owner.
///
/// `PlatformRole::from_str` returns `None` for a role this build cannot expand — the
/// state a rollback past a role's introduction produces. The loader already drops such a
/// grant; if the delegation path treated it as absent, or defaulted it to the weakest
/// role, whoever out-ranks that default could revoke rows they must not touch.
///
/// The owner half is the one that shipped wrong.
/// `match stored_standing(..) { Some(..) => may_delegate(..), None => Err(..) }` was the
/// obvious spelling and it locked root out: the `None` arm returns before anything
/// consults `is_global_owner`, so the short-circuit inside `may_delegate` is never
/// reached. After a rollback past a role's introduction nobody — not even the owner —
/// could revoke the affected grants, and the only remedy was hand-written SQL. The
/// comment above `stored_standing` claimed those rows froze "for everyone but the
/// owner", which is precisely the wrong half.
#[test]
fn an_unexpandable_stored_role_denies_everyone_but_the_owner() {
    let src = read("crates/access/api/src/app_admins.rs");
    // `delegatable` sits beside the stored grant shape in `oxy-access` since the
    // admin split's PR 3; its callers, the grant-table handlers, are `oxy-api-admin`'s
    // `app_admins.rs` since 2026-11-20.
    let grant = read("crates/access/core/src/staff/stored_grant.rs");
    let body = grant
        .split("fn delegatable(")
        .nth(1)
        .expect("`delegatable` is gone — the owner short-circuit lived in it")
        .split("\n}\n")
        .next()
        .unwrap_or_default();

    let owner_arm = body
        .find("None if facts.is_global_owner")
        .expect("`delegatable` no longer lets the Global Owner through on an unnameable role");
    let deny_arm = body
        .find("None => Err(")
        .expect("`delegatable` no longer denies a non-owner an unnameable role");
    assert!(
        owner_arm < deny_arm,
        "the owner arm must precede the catch-all deny, or it is unreachable — which is \
         the exact defect this test exists for"
    );

    // One decision function, used by every caller. Two copies is how the list came to
    // disagree with the writes about whether a row was writable.
    //
    // The create path's decision sits in `app_admin_write.rs`.
    let write = read("crates/access/api/src/app_admin_write.rs");
    for (caller, src, sig) in [
        (
            "lock_and_authorize_existing",
            &write,
            "async fn lock_and_authorize_existing(",
        ),
        ("delete_app_admin", &src, "pub async fn delete_app_admin("),
        ("list_app_admins", &src, "pub async fn list_app_admins("),
    ] {
        let f = src
            .split(sig)
            .nth(1)
            .unwrap_or_else(|| panic!("`{caller}` not found"))
            .split("\n}\n")
            .next()
            .unwrap_or_default();
        assert!(
            f.contains("delegatable("),
            "`{caller}` decides delegation without `delegatable`, so it does not inherit \
             the owner short-circuit"
        );
    }
}

/// Both write paths authorize against a row they hold a lock on, and neither reaches for
/// a second pool connection while holding it.
///
/// `create` closed this and `delete` did not, which is the worse half: a concurrent
/// promotion between an unlocked read and the delete turns an authorized revoke of an
/// `app_operator` into an unauthorized revoke of a `global_admin`. Reading the row IS
/// the entire check for a revoke, so reading one the delete does not hold is not a check.
#[test]
fn both_grant_writes_lock_their_target_and_hold_one_connection() {
    let src = read("crates/access/api/src/app_admins.rs");
    let body_of = |name: &str| -> &str {
        src.split(&format!("pub async fn {name}("))
            .nth(1)
            .unwrap_or_else(|| panic!("`{name}` not found"))
            .split("\n}\n")
            .next()
            .unwrap_or_default()
    };

    // The create path: `write_grant` opens the transaction and only then calls the
    // function that takes the row lock, so both are read as functions of the module.
    let write = read("crates/access/api/src/app_admin_write.rs");
    let write_fn = |sig: &str| -> String {
        write
            .split(sig)
            .nth(1)
            .unwrap_or_else(|| panic!("`{sig}` not found in app_admin_write"))
            .split("\n}\n")
            .next()
            .unwrap_or_default()
            .to_string()
    };
    assert!(
        write_fn("async fn lock_and_authorize_existing(").contains("lock_exclusive()"),
        "`lock_and_authorize_existing` reads the target grant without a row lock"
    );
    let create_body = write_fn("pub async fn write_grant(");
    let lock_call = create_body
        .find("lock_and_authorize_existing(")
        .expect("`write_grant` no longer takes the row lock through `lock_and_authorize_existing`");

    for (name, body, lock) in [
        ("create_app_admin", create_body.as_str(), Some(lock_call)),
        ("delete_app_admin", body_of("delete_app_admin"), None),
    ] {
        let begin = body
            .find("db.begin()")
            .unwrap_or_else(|| panic!("`{name}` no longer opens a transaction"));
        let lock = lock.unwrap_or_else(|| {
            body.find("lock_exclusive()")
                .unwrap_or_else(|| panic!("`{name}` reads the target grant without a row lock"))
        });
        assert!(
            begin < lock,
            "`{name}` locks before opening its transaction, so the lock is not held for \
             the write — the read and the write must sit in one transaction"
        );

        // And the caller's OWN standing is loaded before any of it.
        //
        // `actor_facts` goes to `&db`, so calling it inside the transaction borrows a
        // second pool connection while this request holds one plus a locked row. N
        // concurrent revokes against an N-connection pool then wedge each other until
        // the acquire timeout. `invalidate_admin_cache()` runs after every write here, so
        // the TTL cache is cold exactly when concurrent writes are most likely — the
        // miss is the common path, not the rare one.
        //
        // Pinned because nothing else can catch it: the decision is identical either
        // way, so the regression produces no wrong answer, no failing assertion
        // anywhere else in this suite, and no symptom at all until the pool saturates.
        let facts = body
            .find("actor_facts(")
            .unwrap_or_else(|| panic!("`{name}` no longer loads the actor's standing"));
        assert!(
            facts < begin,
            "`{name}` loads the actor's standing inside its transaction — that is an \
             `&db` await holding `FOR UPDATE`, so it borrows a second pool connection \
             while pinning a row"
        );
    }
}

/// A re-scope must be legible in the audit trail.
///
/// The `before` payload carried `{role, scope_all}` only, so `Orgs([acme])` →
/// `Orgs([globex])` recorded an identical shape on both sides with no way to see what
/// the grant used to reach. Re-scoping is the most likely edit this console sees — it is
/// the one the change's own end-to-end verification performed.
#[test]
fn the_grant_audit_records_scope_on_both_sides() {
    let src = read("crates/access/api/src/app_admins.rs");
    let body_of = |name: &str| -> &str {
        src.split(&format!("pub async fn {name}("))
            .nth(1)
            .unwrap_or_else(|| panic!("`{name}` not found"))
            .split("\n}\n")
            .next()
            .unwrap_or_default()
    };

    // The create path's audit entry is `record_change` in `app_admin_write.rs`: its
    // `before` and `after` payloads are built in that function and handed to `.change(`.
    let write = read("crates/access/api/src/app_admin_write.rs");
    let create = write
        .split("async fn record_change(")
        .nth(1)
        .expect("`record_change` not found in app_admin_write")
        .split("\n}\n")
        .next()
        .unwrap_or_default();
    assert!(
        create.contains(".change("),
        "the create path no longer records a before/after"
    );
    // The quoted JSON key, not the bare identifier: the identifier also names the local
    // bindings and the response field further down the function, which is how this
    // counted five and proved nothing.
    assert_eq!(
        create.matches("\"scope_org_ids\":").count(),
        2,
        "the create path's audit entry must carry `scope_org_ids` on BOTH sides; a \
         re-scope is invisible with it on only one"
    );

    let delete = body_of("delete_app_admin");
    let deleted_change = delete
        .split(".change(")
        .nth(1)
        .expect("`delete_app_admin` no longer records a before/after");
    assert!(
        deleted_change.contains("\"scope_org_ids\":"),
        "`delete_app_admin`'s audit entry must record what the revoked grant reached"
    );
}

/// A denial reaches the client with its reason.
///
/// `DelegationDenial::as_str` is documented as "carried out to the API so the console can
/// say which bound was hit", contrasted against a plain forbidden that "sends the
/// operator to ask someone why". A bare `StatusCode::FORBIDDEN` cannot keep that promise:
/// the frontend reads `err.response.data.message` and rendered the axios default.
#[test]
fn a_delegation_denial_carries_its_reason_to_the_client() {
    let src = read("crates/access/core/src/staff/delegation.rs");
    assert!(
        src.contains("impl axum::response::IntoResponse for Refusal"),
        "`Refusal` no longer renders itself, so the denial cannot reach the client"
    );
    assert!(
        src.contains("\"message\":"),
        "the refusal body must carry `message` — the field the console's error handler \
         already reads"
    );
    assert!(
        src.contains("\"denial\":"),
        "the refusal body must carry the stable `denial` id for clients that branch"
    );
    // The helper the docs used to name. Its absence is deliberate: it took a
    // `&DatabaseConnection` and so could not run against the locked row inside a
    // transaction, which is the check that matters.
    assert!(
        !src.contains("pub async fn deny_undelegatable"),
        "`deny_undelegatable` is back — no correct handler can call it, and naming it in \
         the docs sends the next author around the row lock"
    );
}

/// Every **read** on the airway admission console that returns per-tenant rows
/// must narrow them to the caller's platform scope.
///
/// The write half is mechanised above; this is its counterpart, and it exists
/// because the read half shipped with a hole. `platform_cap_guard` decides on
/// `Resource::platform()`, so a bounded `global_admin` reaches this console and
/// the handler is the only thing left — and `preview_policy` did not even take
/// an `AuthenticatedUserExtractor`, so a grant bounded to two orgs could
/// enumerate every tenant's airway pipelines: `pipeline_ref` is
/// `{workspace_id}:{real path}`, `resource` names tables inside their
/// pipelines, and an `unevaluated` entry quotes their `.airway.yml`.
///
/// What made that a defect rather than a judgement call is that three doc
/// blocks shipped alongside the *other* fences claimed the surface was
/// covered. A doc that reads as coverage is worse than none, so the claim is
/// pinned here instead of restated there.
///
/// Asserted per handler body, not file-wide: `handlers.rs` and `preview.rs`
/// each hold several functions, and a file-wide needle is satisfiable by the
/// wrong one — the defect this file has now re-learned four times.
#[test]
fn scoped_admin_reads_on_the_airway_console_filter_by_scope() {
    let sites: &[(&str, &str)] = &[
        (
            "crates/agentic/airway-api/src/admin/handlers.rs",
            "get_config",
        ),
        (
            "crates/agentic/airway-api/src/admin/preview.rs",
            "preview_policy",
        ),
    ];

    for (file, handler) in sites {
        let src = read(file);
        let body = src
            .split(&format!("pub async fn {handler}("))
            .nth(1)
            .unwrap_or_else(|| panic!("`{handler}` not found in {file} — renamed or moved?"))
            .split("\n}\n")
            .next()
            .unwrap_or_default();

        // The extractor is half of it: without the gate's `AdminScope` there is
        // nothing to narrow by, which is exactly how `preview_policy` shipped.
        assert!(
            body.contains("AdminScope"),
            "`{handler}` ({file}) takes no `AdminScope`, so it cannot know whose rows \
             it may return. The capability guard decides on a resource with no org, so a \
             grant bounded to one tenant reads every other one here."
        );
        // And it narrows by it: the gate's reach, never a second spelling of it.
        assert!(
            squash(body).contains("scope.org_vec()") || squash(body).contains("scope.orgs()"),
            "`{handler}` ({file}) does not narrow by `scope.orgs()`. Every read on this \
             console that returns per-tenant rows narrows them; the docs in \
             `oxy-api-airway`'s `admin/mod.rs` and `handlers.rs` state that as a property of the \
             whole surface."
        );
    }
}

/// The grant's scope is read **once, at the staff gate** (`AdminScope`, 2026-12-04).
///
/// Before it, every handler re-read the caller's `app_admins` row through one of six
/// helpers (`deny_out_of_scope*`, `list_scope`, `scope_org_filter*`), and a handler
/// that forgot was a cross-tenant read: the observability `cost` / `apps` /
/// `resources` routes and the scheduled registry shipped that way. A handler now takes
/// the `AdminScope` the door resolved, and an `{org_id}` / `{workspace_id}` in the path
/// is refused at the gate (`fence_path_ids`) before any handler runs.
///
/// These files still call a self-reading helper, each for a reason: they are not behind
/// the staff door (`assume`, the sandbox-staff token), they compute one *person's*
/// reach rather than the caller's (`user_scope`). The custom-app batch path
/// (`split_by_scope`) left it on 2026-12-04: it takes the door's scope. The list only shrinks: a file not
/// on it fails, and a file on it that no longer calls one fails until its line goes.
const SELF_READING_SCOPE_BACKLOG: &[&str] = &[
    "crates/access/api/src/assume.rs",
    "crates/identity/api/src/admin/user_scope.rs",
    "crates/identity/api/src/user_tokens/sandbox_staff.rs",
];

/// `*.rs` under a `src/` beneath `dir`, skipping build output.
fn crate_sources(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if path
                .file_name()
                .is_some_and(|n| n == "target" || n == "tests")
            {
                continue;
            }
            crate_sources(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs")
            && path.components().any(|c| c.as_os_str() == "src")
        {
            out.push(path);
        }
    }
}

#[test]
fn admin_handlers_take_their_scope_from_the_gate() {
    // Open parens: the bare names appear in prose, and airway's own
    // `deny_out_of_scope_for_workspace(&db, &scope, ..)` takes the gate's scope.
    const SELF_READERS: &[&str] = &[
        "deny_out_of_scope(",
        "deny_out_of_scope_opt(",
        "deny_out_of_scope_platform(",
        "list_scope(",
        "scope_org_filter(",
        "scope_org_filter_checked(",
    ];
    let root = repo_root();
    let mut files = Vec::new();
    crate_sources(&root.join("crates"), &mut files);
    assert!(files.len() > 500, "scanned only {} files", files.len());

    let mut found: Vec<String> = files
        .iter()
        .filter_map(|path| {
            let rel = path
                .strip_prefix(&root)
                .ok()?
                .to_string_lossy()
                .replace('\\', "/");
            // The gate's own home, and in-crate unit tests that exercise the old readers.
            if rel.starts_with("crates/access/core/") || rel.ends_with("_tests.rs") {
                return None;
            }
            let src = read(&rel);
            SELF_READERS
                .iter()
                .any(|needle| src.contains(needle))
                .then_some(rel)
        })
        .collect();
    found.sort();

    let unlisted: Vec<&String> = found
        .iter()
        .filter(|f| !SELF_READING_SCOPE_BACKLOG.contains(&f.as_str()))
        .collect();
    assert!(
        unlisted.is_empty(),
        "these files read the caller's grant scope themselves instead of taking the \
         `AdminScope` the staff gate resolved: {unlisted:?}. Take `scope: AdminScope` \
         and call `scope.require(org_id)` / `scope.orgs()`."
    );
    let stale: Vec<&&str> = SELF_READING_SCOPE_BACKLOG
        .iter()
        .filter(|f| !found.iter().any(|g| g == *f))
        .collect();
    assert!(
        stale.is_empty(),
        "{stale:?} no longer read scope themselves: delete their lines from \
         `SELF_READING_SCOPE_BACKLOG`, which only shrinks."
    );
}
