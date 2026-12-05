# oxy-surface-core

**What every HTTP surface needs in order to be a surface — and nothing a single
bounded context owns.** `oxy-server` and every `api-*` surface crate sit on top of
this crate, so an edit here rebuilds all of them. That is the whole reason the
scope is narrow: app-core is the most expensive place in the workspace to put
code that changes.

The rule is S9 in `internal-docs/domain-boundaries.md`, enforced by
`src/charter_tests.rs`.

## What belongs here — four kinds

| Kind | Means | Examples |
| ---- | ----- | -------- |
| `Request` | Request state and context every surface reads | `app_state` (the `PlatformDatabase` alias and `compiled_revisions()`; `AppState` itself, `bare_app_state` and the `FromRef<AppState>` impls are `oxy-server`'s `app_state` since domain S1-6c), `sub_states` (the typed pieces of `AppState` a surface takes instead of it, domain S1: the surface's router is concrete over its own state and applies it inside the surface, decided 2026-12-01, so handler codegen stays in the surface crate; `oxy-server` builds the value with `FromRef<AppState>` at the mount), `process_role`, `config`, `workspace_org`, `session`, `pods` (pod placement); `forwarded`, `origin` and `shutdown` are now re-exports of `oxy_shared::*` (`serve_mode` left for `oxy_shared::serve_mode` in depth E10). The host cluster (`org_host_dispatch` and the rest) and the hosts config are `oxy_host_dispatch`'s only, since domain S2-c deleted the re-exports here; so are the request link bases (`oxy_host_dispatch::link_base`) |
| `Authz` | Authorization and refusal plumbing (the decisions stay in `oxy-authz`) | `member_authz`, `agent_refusal`, `agent_body` (`gate_response` is `oxy_host_dispatch`'s), and `assume`, `org_context` and `app_scope_guard` are `oxy-server-authz`'s since D5 |
| `Service` | Cross-cutting services with no owning context | `audit`, `pagination`, `http_cache`, `rate_limit` (`compiled_reader` went to `oxy-compile-runtime` in domain S2-f2c; `sql_kind` and `write_hold` went to `oxy-workspace-runtime` in depth E10; `listener`, the task router's LISTEN settings, to `oxy-server` in domain S2-e) |
| `Seam` | Traits that let a lower crate call up without depending up | `function_seam`, `decision_seam`; `semantic_pin_seam` is now a re-export of `oxy_shared::semantic_pin_seam` |

`custom_app_environment` and `ttl_lru` (BACKLOG rows) are likewise one-release
re-exports of `oxy_shared::custom_app_environment` / `oxy_shared::ttl_lru`: new code
names the `oxy_shared` path. Their rows go when the shims do.

**`pods` is the split-fleet routing authority** (route roles; servability is
`oxy-compile`'s `pod_servability` since domain S2-f3; `RoleRouter` and its `IdeState` / `FleetState` are `oxy-server`'s
`router` since domain S1-6b, and the role middleware and the Factory relay are
`oxy-server`'s `role_middleware` and `ide_proxy` since domain S2-j). Invoke
`/crates/server:oxy-route-classification` before changing it: FS-touching routes
must be `IdeOnly`, persisted-data reads must stay `FleetOk`.

## Admission test — all four must hold

1. **No owning context.** If the module's honest name starts with a product
   noun (custom apps, notifications, widgets, frontline, billing, usage…), it
   has an owner and belongs in that owner's domain crate, not here.
2. **Stable.** It changes rarely. Code that changes often goes *sideways* into
   an `api-<context>` surface, where an edit rebuilds that surface and the binary
   only.
3. **Shared.** Two or more crates above it use it. A module only one crate uses
   belongs in that crate.
4. **No routes, entities or migrator.** Routes live in a surface, entities in
   `entity`, migrations in `migration`.

"Two surfaces both need it" satisfies (3) only. It is the reason to look for a
domain crate both can depend on, not a reason to land here.

## The guard

`charter_tests.rs` holds two closed lists that together must name every
`pub mod` in `lib.rs`, each exactly once:

- **`CHARTER`** — modules that pass the test, each tagged with its kind. Adding
  one is a deliberate act a reviewer sees: name the kind, and be ready to say
  which of the four tests it passes.
- **`BACKLOG`** — modules that are here but have an owner, each with the crate
  it belongs in. **Shrink-only**: never add a row. A module leaving (moved to
  its owner) deletes its row; the test fails on a stale row.

A new module in neither list fails the test. So does a listed module that no
longer exists.

## Where things go instead

- A custom-app concern → `oxy-custom-apps` (domain) or `oxy-api-custom-apps` (HTTP).
- Org / team / membership logic shared by several contexts → `oxy-tenancy`.
- Notifications (`ctx.notify`, the kind catalogue, platform notices), an app's
  audience and its home widgets → `oxy-notifications` (out in domain S2; it names
  the kernel only, so infrastructure goes through its `ports`).
- A vendor client (SES, Slack, …) → its own P2 integration crate.
- A context's HTTP handlers → its `api-<context>` surface, never here or in `oxy-server`
  (S8).
