# Router module guide

Reference for the HTTP surface in [`crate::router`]. Everything below is
mounted under `/api` by `oxy serve` (`crate::commands::serve`).

## Module layout

| Module | Contents |
|---|---|
| [`mod.rs`](./mod.rs) | `AppState`, `WorkspaceExtractor`, shared `build_cors_layer`, router tests |
| [`entry.rs`](./entry.rs) | `api_router` / `internal_api_router` — assembles the full router, applies CORS, timeout, Sentry |
| [`public.rs`](./public.rs) | Routes with no *user session* gate (the Stripe webhook receiver and the OAuth callbacks; the health probes are `oxy-server`'s `core_routes` and, like the other receivers — Slack, Toast's `POST /webhooks/toast/orders` (`oxy-api-world-model`), the GitHub App's `POST /webhooks/github` (`oxy-api-github`) and `POST /webhooks/apps/{org}/{app}/{fn}` with its non-production twin `POST /webhooks/apps-env/{environment}/{org}/{app}/{fn}` — are merged beside it through `SurfaceSeams::public`, and authenticate the sender by HMAC instead) |
| [`global.rs`](./global.rs) | Cloud-only flat routes (the admin console; logout is `oxy-api-identity`'s, org chat `oxy-api-threads`', work `oxy-api-operating-graph`'s) |
| [`workspace.rs`](./workspace.rs) | The `/{workspace_id}/…` tree and every per-resource sub-builder |
| [`protected.rs`](./protected.rs) | Cloud/local composition: which route sets are mounted and which middleware wraps them |
| [`openapi.rs`](./openapi.rs) | Curated `utoipa` router used by Swagger UI |

## Middleware stacks

Both modes share the same outer wrapping from `entry.rs`:

```
CORS → global 60s timeout → Sentry → <router>
```

The protected-route inner stack differs by mode:

- **Cloud** (`apply_middleware`): `auth_middleware(AuthState::built_in)` → `timeout_middleware`
  then `workspace_middleware` on every `/{workspace_id}/…` request.
- **Local** (`apply_local_middleware`): `auth_middleware(AuthState::guest_only)` → `timeout_middleware`
  then `local_context_middleware` on every `/{workspace_id}/…` request.

`build_global_routes` (org routes) is **not** mounted in local mode.

Inside the cloud auth layer, `token_grant_scope_middleware` answers 404 to a grant-bound API
token (`all_access = false`) on every flat route that cannot honour its grants. The honoured
set is the `treatment` match in `api/middlewares/token_grant_scope.rs`; a new flat route is
refused until it is listed there. An all-access token that an org has blocked keeps the flat
routes and loses that org's data only: `WHEN_BLOCKED` in the same file says, route by route,
how each membership-keyed handler leaves the blocked org out, and a route missing from it is
refused to such a token. Sessions, legacy keys and all-access tokens no org has blocked are
untouched.

The `/orgs/{org_id}/github/*` and `/user/github/*` subtrees below are no longer
defined here: they live in the sibling `oxy-api-github` crate and are injected by
the composition root (`oxy-server`) through `api_router`'s `SurfaceSeams::api` seam,
merged into the protected tree before `apply_middleware` (cloud mode only). They
re-apply their own `org_middleware` + `subscription_guard`; oxy-app no longer
depends on them. Its GitHub App webhook receiver (`POST /webhooks/github`) left
`public.rs` on 2026-11-15 for the same crate, merged beside the public tree
through `SurfaceSeams::public` (role in its `public_route_roles()`).

A surface whose handlers start or read agentic runs (`oxy-api-documents`'
`/documents/ask`, Slack's webhooks, since depth agentic-4 B3 the custom-app
public tree with its one-shot ask, and since B4 Airway's leases and the
schedules' run-now and backfill on the workspace seam) hands its router in as a
**builder** instead, `fn(&AgenticDrivers) -> Router` in `oxy-server`'s
`driver_seams` (depth agentic-4 B2): the router assembly calls it once the
agentic driver ports exist and merges the result into the same `api` /
`workspace` / `public` seam (the workspace one before the workspace middleware
is applied), so the path,
the middleware order and the role declaration (still in `SurfaceSeams`) are
unchanged. The handler takes the port in a closure, never an `Extension`.

Likewise the IDE's World Model Graph (`/semantic/world-model*`) and peer cohorts
(`/semantic/cohort`) are absent from the workspace tree below: they live in
`oxy-api-world-model` (`workspace_routes()`, roles in `workspace_route_roles()`)
and arrive through the `SurfaceSeams::workspace` seam, merged inside the
`/{workspace_id}` nest before the workspace middleware. Their customer-app twins
are still mounted by `public.rs`.

The token routes below — `/user/tokens*`, `/user/token-options`, `/auth/token`,
`/auth/browser-ticket*`, `/auth/cli/*`, `/auth/oidc/exchange`,
`/auth/tokens/revoke-leaked`, `/orgs/{org_id}/{service-accounts,tokens,token-policy}*`,
`/admin/{sandbox-agent,standing}-tokens*` and the workspace's `/api-tokens` —
are `oxy-api-identity`'s (2026-11-13), served at the same paths
through the `api`, `public`, `workspace` and `admin` seams (roles in its
`route_roles()`, `public_route_roles()` and `workspace_route_roles()`). So, since
2026-11-15, is signing in: `/auth/{config,session,oauth/state,google,github,okta}`,
`/auth/magic-link/*`, `/auth/return-to/validate`, `/auth/dev-login`, the mobile
app's `/auth/mobile/*`, `GET /user` (public seam) and `/logout` with
`/auth/mobile/authorize` (api seam). The session they mint stays below, in
`oxy_app_core::session` (since 2026-11-21), which
the surfaces import directly.

The operating graph — `/work`, `/work/{id}` and
`/orgs/{org_id}/{locations,roles,assignments}*` — is `oxy-api-operating-graph`'s
(2026-11-14), served at the same paths through the `api` seam (the org half
re-applies `org_middleware` + `subscription_guard`; roles in its `route_roles()`).

## Route tree

The tree below is a hand-written orientation map — read it to learn the *shape*
of the surface and where a new route belongs. It is **not** the authoritative
list: for that, run `oxyc routes` (or `oxyc routes --json`), which
prints every endpoint the binary mounts from a catalog
`crates/route-catalog/build_route_catalog.rs` extracts from these very files at
build time. `oxy-route-catalog` holds the table, its types and search, and the
completeness tests beside them.

Legend: `🌐` public · `☁️` cloud only · `🏢` cloud + local (per-workspace)

### 🌐 Public (always mounted)

```
GET    /health  /ready  /live  /version
GET    /auth/config
POST   /auth/google  /auth/github  /auth/okta
POST   /auth/magic-link/request  /auth/magic-link/verify
POST   /auth/cli/exchange        (`oxyc login`: redeem the one-time code for a token — the login's, or the sandbox agent token or agent token the code was approved for)
POST   /auth/cli/device          (`oxyc … --no-browser`: start a device-code request — challenge, hostname and the `/cli-auth` ask — for a device code and a user code; rate-limited per client)
POST   /auth/cli/device/poll     (`oxyc … --no-browser`: poll with the device code and PKCE verifier; `pending` / `slow_down`, then the approved token once, or 400 `access_denied` / `expired_token` / `invalid_code`; rate-limited per client)
POST   /auth/browser-ticket/redeem (`oxyc login-link`: a browser redeems a token's one-time ticket for a session that acts as that token)
POST   /auth/oidc/exchange       (trusted access: a GitHub Actions OIDC token for a 15-minute `oxy_ci_` token; rate-limited per client)
POST   /auth/tokens/revoke-leaked (leak response: revoke reported new-format tokens, never a legacy key; rate-limited per client)
GET    /user
GET|POST /auth/dev-login          (404s unless OXY_DEV_LOGIN_EMAILS is set)
```

### ☁️ Global — cloud only

```
GET    /logout
GET    /orgs                                  (no POST: staff/partners create orgs)
POST   /invitations/{token}/accept

/orgs/{org_id}/                              (org_middleware)
├── GET / · PATCH / · DELETE /
├── GET /members
├── PATCH  /members/{user_id}
├── DELETE /members/{user_id}
├── GET /invitations · POST /invitations
├── DELETE /invitations/{invitation_id}
├── POST /onboarding/demo · /onboarding/new · /onboarding/github
├── GET /workspaces                          (oxy-api-workspaces)
├── DELETE /workspaces/{id}                   (oxy-api-workspaces)
├── PATCH  /workspaces/{id}/rename            (oxy-api-workspaces)
├── GET|PUT /token-policy                    (org admin; PUT session-only — API-tokens Phase 5)
└── /github/
    ├── GET /repositories · /branches · /namespaces
    ├── POST /namespaces/pat · /namespaces/installation
    └── DELETE /namespaces/{id}

/user/github/
├── GET  /account · DELETE /account
├── GET  /account/oauth-url
├── GET  /installations · /installations/new-url
└── POST /callback

/user/tokens/                                 (session only — a token cannot manage tokens)
├── GET  /   · POST /                         (POST with `kind: "sandbox_agent"` mints an `oxy_sbx_` token: staff only, per app; with `staging: true` it is also granted each app's staging — a draft publish and the loop there, never a promote)
├── GET  /{id} · PATCH /{id} · DELETE /{id}
├── POST /{id}/extend · /{id}/regenerate      (PATCH, extend and regenerate answer 409 for a sandbox agent token and for an agent token)
└── GET  /{id}/activity
GET    /user/token-options                    (session only; `sandbox_agent.staging: true` says this server takes the staging option on a mint)
GET|DELETE /auth/token                        (the calling token, about itself)
POST   /auth/cli/authorize                    (session only — `oxyc login`: a one-time code for the CLI's challenge; with `mint`, a code for a sandbox agent token, or with `mint.kind: "agent"` for an agent token: an all-access `oxy_pat_` of the agent's own, for hours, or with `mint.kind: "service_account"` for an org service account's `oxy_sat_` (the account created when the org has none of that name; only an org owner or admin approves), or with `mint.kind: "trust_policy"` for a service account and a trust policy publishing one app (`oxyc init-ci`), which mints nothing: the exchange answers `{ registration }`. A token, or the browser session a token opened, answers 403 `session_required`)
POST   /auth/cli/trust-policy/preview     (session only — what approving a `mint` of `kind: "trust_policy"` (`oxyc init-ci`) would write: the org, the account (new or existing), the app, the repository as GitHub names it, the workflow and environment, and whether the policy is already there. Every check the approval makes; nothing written)
POST   /auth/cli/service-account/preview  (session only — what approving a `mint` of `kind: "service_account"` would create: the org, the account (new or existing) and its role, the token's name and lifetime, its one org-wide grant. Every check the approval makes; nothing written)
GET    /auth/cli/device/requests/{user_code}  (session only — a pending device-code request, for the `/cli-auth/device` page to lay out; 404 once decided or lapsed)
POST   /auth/cli/device/requests/{user_code}/approve (session only — approve it with the `mint` body `/auth/cli/authorize` takes, checked the same way; a refusal also refuses the request, with that reason)
POST   /auth/cli/device/requests/{user_code}/deny    (session only — decline it; the polling CLI stops with `access_denied`)
POST   /auth/browser-ticket                   (a personal token only — `oxyc login-link`: a one-time ticket that signs a browser in as the calling token)

/admin/sandbox-agent-tokens                   (`operate_platform`; rows narrowed to the grant's orgs)
├── GET  /
└── POST /{id}/revoke

/admin/standing-tokens                        (`manage_platform_grants`; session only; an unbounded grant only — a bounded one gets 403)
├── GET  /                                    (personal tokens carrying `platform` or `partner`, newest first, at most 500)
└── POST /{id}/revoke                         (idempotent; 404 for any other token)
```

### 🏢 Workspace — `/{workspace_id}/…`

Mounted in both modes. Cloud uses the real workspace UUID; local always uses
`LOCAL_WORKSPACE_ID` (nil UUID).

```
/{workspace_id}/
├── Git / workspace ops
│   ├── GET    /details · /status · /revision-info
│   ├── GET    /branches
│   ├── DELETE /branches/{branch_name}
│   ├── POST   /switch-branch · /pull-changes · /push-changes · /force-push
│   ├── POST   /abort-rebase · /continue-rebase
│   ├── POST   /resolve-conflict-file · /unresolve-conflict-file · /resolve-conflict-with-content
│   ├── GET    /recent-commits
│   └── POST   /reset-to-commit
│
├── /workflows/          list, get, run, run-sync, logs, runs CRUD, bulk-delete
├── /automations/save
├── /threads/            list, create, delete-all, bulk-delete, get, delete, stop  (oxy-api-threads)
├── /agents/             list  (oxy-api-threads)
├── /api-tokens          the tokens that can reach this workspace (read-only, admin)
│                        (`/api-keys/` was beside it until legacy API keys were
│                        removed, 2026-11-16)
├── /files/              tree, diff-summary, get, from-git, revert, save,
│                        delete(-file|-folder), rename-(file|folder), new-(file|folder)
├── /databases/          list, create, test-connection, sync, build, clean
├── /integrations/       looker: list, {name}/test  (oxy-api-workspace-config; test is admin-gated)
├── /secrets/            list, create, bulk, get, update, delete, reveal  (admin-gated)
├── /traces/             traces_routes()
├── /metrics/            metrics_routes()
├── /execution-analytics/
├── /analytics/          agentic_router() (chart pipeline)
│
├── /meta                                  (oxy-api-workspaces)
├── /members · /members/{user_id}         (put / delete role overrides; oxy-api-workspaces)
├── /oxy-access · /app-integrations       (oxy-api-workspaces)
├── /artifacts/{id} · /charts/{file_path} · /logs   (oxy-api-threads)
├── /events · /events/lookup · /events/sync
├── /blocks
├── /runs/{source_id}/{run_index}          (cancel)
├── /onboarding-readiness
├── /sql/{pathb64} · /sql/query   (oxy-api-semantic, merged through the workspace seam)
├── /semantic · /semantic/compile · /semantic/topic/{file_path_b64} · /semantic/view/{file_path_b64}   (oxy-api-semantic, workspace seam; compile + execute go through airlayer + agentic-connector)
└── /results/files/{file_id}               (get, delete; oxy-api-threads)
```

## Where to add a new route

1. **Per-workspace resource** → add a builder in `workspace.rs` and nest it in
   `build_workspace_routes`. It will automatically be available in both cloud
   and local modes.
2. **Org-level / cloud-only** → add it in `global.rs`. It will not be mounted
   in local mode.
3. **No auth required** → add it in `public.rs`. It is mounted in both modes.
4. **Admin-only** → take a `role_guards` extractor in the handler (the
   workspace's secrets, `oxy-api-workspace-config` since 2026-11-15, take
   `WorkspaceAdmin` that way), or add your own middleware alongside an
   existing route group.
