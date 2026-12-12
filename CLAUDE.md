# Claude Code Assistant Guidelines

> **Injected into every API call**, together with `product-context.md` and
> `internal-docs/backend-architecture.md` (both `@`-imported below). State each rule
> **once**, in the section that owns it. A recap section is how three copies of the
> `--local` rule accumulated here; if a rule feels worth repeating, the first
> statement is the one to sharpen. Anything retrievable by reading the code in a
> minute belongs in the code or a crate-local `CLAUDE.md`, not here.

Oxy (brand: **Oxygen**) is a Rust workspace + web frontend. The `oxy` CLI/server
binary lives in the `server` crate (`oxy-server`, the default workspace member): the
CLI commands, the router assembly and the long-lived commands, mounting the API surfaces
(`crates/api-*`) over the domain and runtime crates below them. (`oxy-app`, the library
that once held almost all the code, was decomposed into those crates and deleted on
2026-11-25: `internal-docs/domain-boundaries.md`, "End state: no `oxy-app`".)

- **Rust** · **async** Tokio · **ORM** Sea-ORM (PostgreSQL) · **HTTP** Axum
- **Frontend** Vite + React + TypeScript, **pnpm** (never npm/yarn)

## Workspace Layout

```
crates/
  server/                   # (oxy-server) the `oxy` BINARY — composition root (main.rs + router
                            #   assembly) that mounts the API surfaces, the CLI commands, the
                            #   background drivers, and the hosts of serve/start/worker.
                            #   Default member.
  composition/commands/     # (oxy-commands) the serve/worker bodies, recovery drivers + local/dev seeding,
                            #   moved out of oxy-server behind host ports it implements; only oxy-server
                            #   depends on it (T2)
  composition/{compile-runtime,workspace-runtime}/  # (oxy-compile-runtime, oxy-workspace-runtime)
                            #   the compile worker and the workspace runtime oxy-server composes
  api-<context>/            # (oxy-api-*) HTTP surface crates oxy-server mounts — one bounded context
                            #   each (github, tenancy, documents, frontline, custom-apps,
                            #   experiment, decision); no surface depends on another. Placement rules S1–S7 and the
                            #   per-crate review: internal-docs/domain-boundaries.md
  tenancy/                  # (oxy-tenancy) Tenancy domain logic shared across contexts: org teams +
                            #   app-access grants. Below oxy-server and the api-* surfaces; no routes
  composition/config-loader/  # (oxy-config-loader) Config adapter: implements the oxy-config ports (the loader)
                            #   and publishes the workspace to requests. T2, named by oxy-server
                            #   only; internal, not published
  kernel/config/            # (oxy-config) The config language: config.yml model, parsing,
                            #   validation, LLM config schema, and the workspace ports
                            #   (workspace_source, which oxy implements). T0, names no internal crate
  identity/authn/           # (oxy-authn) Authentication — who you are
  kernel/authz/             # (oxy-authz) Authorization — what you may do. THE authority model
  access/{core,api}/        # (oxy-access, oxy-api-admin) authz enforcement (fact loading, guards)
                            #   and the staff console surface
  kernel/entity/            # Sea-ORM entities (migrations: infrastructure/migration/)
  kernel/semantic/          # (oxy-semantic) Authoring schema of view/topic files (JSON Schema types for
                            #   `oxyc validate`); parses nothing — the one parser is oxy-airlayer-compat's
  semantic-model/{core,api}/  # (oxy-preagg, oxy-api-semantic) pre-aggregation runtime + the semantic,
                            #   scan and pre-agg routes
  kernel/shared/            # (oxy-shared) Shared types, errors, infra
  kernel/{http,sql-rules,duckdb-limits,migration-tolerance,cli-shim,forecast,simulation}/
                            # the other T0 leaves: vocabulary and small helpers (some do I/O;
                            #   the kernel allowlist in scripts/ci/crate-layers.toml names what each may use)
  metric-monitoring/{core,api}/  # (oxy-metric-monitoring, oxy-api-metric-monitoring) Anomaly
                            #   monitors / metric tree
  cameras/{core,api}/       # (oxy-cameras, oxy-api-cameras) Camera fleet domain
  experiment/ previews/ workspace-health/ world-model/   # each {core,api}: (oxy-<d>, oxy-api-<d>)
  billing/{core,api}/       # (oxy-usage-report, oxy-api-billing) usage report + billing
  data-plane/ documents/ github/ observability/ threads/ workspace-config/   # each api/: (oxy-api-<d>)
  tooling/test-utils/       # (oxy-test-utils) Fixtures & mocks
  tooling/guards/           # (oxy-guards) Workspace-wide source/manifest guard tests; test-only
  agentic/
    core/ runtime/ pipeline/ analytics/ automation/ airway/
    connector/ http/ llm/ semantic/ ports/   # see crates/agentic/CLAUDE.md for layering
    airway-api/ analytics-api/ automation-api/  # (oxy-api-airway, -eval, -automations) the
                            #   domains' HTTP surfaces (T2), oxy-server mounts them
  infrastructure/semantic/  # (oxy-airlayer-compat) airlayer compatibility shim
  infrastructure/observability/  # (oxy-observability) Customer-facing observability (trace store) backend
  infrastructure/airconductor/queue/  # (oxy-airconductor) the durable task queue, out of
                            #   agentic-runtime's orchestrator (AC1); T1, below the runtime
  infrastructure/airconductor/worker/  # (oxy-airconductor-worker) the coordinator and worker
                            #   pool, the rest of that orchestrator (AC1); T1, beside the queue
  infrastructure/            # T1 plumbing (phase D W4b), each in its own dir:
    route-catalog/          # (oxy-route-catalog) generated GET /api/_catalog table; its build script
                            #   reads the surfaces without depending on them. oxy-server hands it in
    app-core/               # (oxy-surface-core) What every surface needs, nothing a context owns:
                            #   request state, authz plumbing, audit, seams. Scoped (S9)
    oxy-compile/            # (oxy-compile) Compile boundary: workspace FS → Postgres rows
    migration/              # (migration) Sea-ORM migrations, the central migrator
    git/                    # (oxy-git) Git client / worktree ops
    platform/               # (oxy-platform) Platform services
    telemetry/              # (oxy-telemetry) Platform telemetry: OTLP traces+logs → cluster OTel
                            #   collector (ClickStack/HyperDX), stderr JSON format, HTTP request spans
    airhouse/               # (airhouse) Warehouse + connector
    oltp/                   # (oxy-oltp) per-org transactional Postgres (ctx.oltp)
    exec-types/ host-dispatch/ workspace-request/ feature-flags/   # (oxy-<dir>)
  custom-apps/host/         # (oxy-custom-apps-host) the function host (ctx.* bindings); T2, implements FunctionHostFactory
  custom-apps/isolate/      # (oxy-custom-apps-isolate) the V8 isolates Oxy Functions run in; T2, implements IsolateEngine
  integration/{looker,unifi,omni}
web-app/                    # Frontend (see web-app/CLAUDE.md)
sdk/cli/                    # (@oxy-hq/cli) the `oxyc` CLI — the gh-api-style client for
                            #   the HTTP API, plus the customer-account tooling. TypeScript,
                            #   NOT Rust: it replaced `oxy api`, which was deleted from
                            #   the Rust CLI. See internal-docs/oxy-api-cli.md
sdk/cli/skills/             # THE Oxy platform skills — published to oxy-hq/skills and installed
                            #   by customers' agents. Update one in the PR that changes the
                            #   behaviour it describes. internal-docs/platform-skills.md
```

Many crates carry their own `CLAUDE.md` — all `agentic-*`, `authz`, `cameras/core`,
`integration/unifi`, `infrastructure/app-core`, plus the largest (`composition/config-loader`). Read the local one first.

## Build & Test

- **Never `--release`** locally or in CI checks — debug only.
- **`cargo nextest run`**, never `cargo test`.
- **Check every affected package.** A change usually lands in two: `cargo check -p oxy-config-loader`
  *and* `-p oxy-server` (or the `crates/api-*` surface you touched), or `--workspace`.
- After CLI changes, exercise the binary: `cargo build && ./target/debug/oxy <command>`.
- **After any dependency or feature change, run `just hakari`** (regenerates
  `crates/workspace-hack`). CI fails otherwise.
- **Need a separate worktree? `cd "$(just wt-claim <branch>)"`, not `git worktree add`.** A slot
  keeps its path, so its `target/` stays warm, incremental caches included. Release it with
  `just wt-release`. Details, and `just target-gc` for disk: `internal-docs/rust-build-performance.md`.
- **Build and test through `just`, not bare `cargo`.** The heavy recipes queue on a machine-wide
  build lease so parallel agents don't thrash one box; a waiting `build-lease:` line is normal.
- **A flaky test is a bug, not a retry.** Never skip it, add a sleep, or re-run until green: an
  agent that learns re-running works stops fixing code. Find the cause (usually the clock, an
  unordered result, or a wait on a duration instead of a condition), or delete the test and
  say why in the PR.
- **Three rounds, then a person.** When a check still fails after three fix attempts, or three
  pushes running each draw new review findings, stop patching: post what you tried with the
  evidence and ask. The failure is now the thing a person needs to see.

**Never verify with a bare `cargo nextest run`.** That builds and links every test
target in 84 crates. The cost of a test run here is *linking*, not asserting: each
integration-test target is a separate binary statically linking DuckDB + DataFusion +
Arrow + AWS SDK, so it costs a multi-hundred-MB link before the first assertion. Unit
tests share one binary per crate. So scope down, always:

| Verifying | Run |
| --------- | --- |
| Logic in `src/**` (the common case) | `just unit oxy-server` → `cargo nextest run -p oxy-server --lib` |
| One crate end to end | `just test-crate oxy-server` |
| A named area | `just test-filter 'test(authz)' oxy-authz` builds only that crate's tests; without a crate it builds every test binary |
| It still *compiles* | `cargo check --tests -p oxy-server`, or `just test-build` |
| Everything | `just test` — CI's job, rarely yours |

Integration tests live in **grouped** binaries, and this is workspace-wide: **every crate
with integration tests runs a single `tests/integration/` group**. The workspace-wide source
and manifest guards are the test-only `oxy-guards` crate's (`crates/tooling/guards`). Add a new case as a `mod`
inside the matching group — **a new top-level `tests/*.rs` adds a whole new link to every
full run.** A module is not a target, so run one with
`--test <group> -E 'test(<module>)'`.

### Browser tests (UI features)

UI changes under `web-app/` default to a regression flow in `web-app/tests/agentic/flows/`
(Playwright + LLM action selection, ~$0.002/run after first record). The
[`agentic-browser-test`](.claude/skills/agentic-browser-test/SKILL.md) skill owns
authoring/maintenance; drive it via slash commands (`/test-feature`,
`/agentic-test-add-case`, `/run-agentic-tests`, `/fix-agentic-test`,
`/accept-agentic-healing`). Mechanics: `web-app/tests/agentic/README.md`.

### Driving the running app (Playwright MCP)

The `playwright` MCP server (declared in `.mcp.json`) is for **looking at** a change —
clicking through it, screenshotting it, reproducing a reported bug. Different job from
the flows above, which are the committed regression suite: don't hand-drive a flow you
should be writing, don't write a flow to see a page once.

The loop is `just up` (build, start, seed, Vite — idempotent), then read `.oxy-dev/state.json`,
then one `browser_navigate("<frontend_url>/dev-login?as=<persona>&next=<path>")` — that
navigation is the whole sign-in, no OAuth. Each checkout's stack has its own ports (`:5173` is
only slot 0's) over one shared database, so parallel sessions each `just up` in their own
worktree; `--frontend-only` skips the backend build for a web-app-only change. Personas, routes,
and what a 403/409/503 means: the `oxy-run-and-verify` skill.

That is local only. A deployment's `/login` (`aip.dev.oxy.tech` included) is a dead end for an
agent: Google, GitHub and the email link all need a person, so never click them. Run
`oxyc login-link --env dev --next <path>`, then `browser_navigate` to the one-time URL it prints,
a session bounded by your `oxyc` token. No token in a cloud session (exit 4): mint an agent token
the user approves from any device, which the SessionStart hook's message and `oxy-run-and-verify`
("A deployment") spell out. Mechanics: `internal-docs/dev-sign-in.md`.

## `oxyc` — talking to a running deployment

`npm i -g @oxy-hq/cli` (published; `npx @oxy-hq/cli` also works). It is the
`gh api`-shaped client for the Oxy HTTP API — **use it instead of hand-rolling
curl** when you need real data out of dev/staging/prod, and instead of guessing
a route.

```bash
oxyc login --env dev              # browser (URL + code when headless; --no-wait to return it); same credentials file the old `oxy login` wrote
oxyc routes threads --env dev     # discovery, SERVED by GET /api/_catalog — not a baked table
oxyc schema /api/orgs --env dev   # request/response shape for one endpoint
oxyc api /api/orgs --env dev -q '.[].name'   # -f/-F/--input/-q/--paginate, like gh api
```

Two things that mislead if you don't know them: an expired token makes
`GET /api/user` answer **200 with a null body**, which `oxyc whoami` reports as
"no longer resolves to a user" — not a 401; and exit codes are a contract
(`oxyc exit-codes`), so an agent branches on 4=auth / 5=not-found / 6=request
rather than parsing stderr. Full reference: `sdk/cli/README.md` (maintainer's
notes: `internal-docs/oxy-api-cli.md`).

## Committing

**Commit, push and open the PR without asking.** Finishing a piece of work means landing
it on a branch, not leaving it in the working tree for someone to find — an agent that
stops at "72 files are uncommitted" has handed back a liability. This is a standing
instruction; it does not need re-confirming per session.

The bounds it comes with, which are not optional:

- **Never commit to `main`.** Branch first, always — `<type>/<short-area>`.
- **Never force-push**, and never push to a branch you did not create without saying so.
- **Verify before you commit**, not after: the checks that cover what you touched must
  actually have run and passed. A green claim you did not watch happen is worse than no
  claim.
- **Show the change working in the PR body's Demo section** when it can be shown:
  screenshots of each screen it changes (before/after), a GIF of any multi-step flow, the
  output of a changed CLI command or API call, captured from the running app before opening
  the PR. Not every change can be shown; then write `None -- <why>`. It is expected, not
  enforced, so don't build a check for it. The repo is private, so images go on an
  orphan `pr-assets/<branch>` commit and are linked as `github.com/…/blob/<sha>/…?raw=true`;
  `raw.githubusercontent.com` renders broken. Recipe: `internal-docs/pr-demos.md`.
- **Stage only what you changed.** `git add -A` sweeps up other people's dirty files and
  scratch directories; name your paths.
- A change that is risky, destructive, or outward-facing beyond opening a PR — a release,
  a force-push, anything touching production — still gets confirmed first.
- **Every PR gets an automated review** (`internal-docs/code-review.md`): act on its
  findings, or dispute one with a reason in its thread; the next push rechecks it.
  **Never apply the `review-override` label** — overriding a verdict is a person's call.
- **Every PR names its roadmap line.** A PR that adds or changes product behaviour ends
  its body with `Roadmap: <line-id>`, and that trailer is the whole link: **never cite the
  PR in `internal-docs/platform-roadmap.md`** (no `[#n]`; the status refuses one, because
  every PR editing one doc made every pair of PRs conflict). Edit the doc only to start,
  land, add or reword a line, and regenerate the summary when you do. A PR that changes no
  behaviour ends with `Roadmap: none -- <why>`.
  The `roadmap` status fails a `feat`/`fix`/`refactor`/`perf` PR on product code without
  one unless the automated review finds no behaviour change; a
  `chore`/`docs`/`test`/`ci`/`build`/`style` title stands for `none` unless the PR moves a
  line. Mechanics: the `oxy-roadmap` skill.

Conventional Commits, types `feat|fix|refactor|docs|test|build|chore|perf|style|ci`.
Name the **area** after the colon (`fix: web-app chart rendering bug`) — this repo uses
free-text areas, not scoped parens. `commitlint` caps the header at 120 chars and rejects
a capitalized subject, and it fails in a way that reads like success — **confirm the SHA
moved** (`git log -1 --oneline`) rather than trusting the command's exit.

## Code Style

**Rust** — errors via `thiserror`/`OxyError` (`oxy_shared::errors`); logging via `tracing`,
**never `println!` in library crates**; CLI output via the `StyledText` trait from
`oxy_shared::theme` (re-exported at `oxy_config_loader::theme`).

**Frontend** — **pnpm only**, and `pnpm exec <tool>` never `npx`; format with Biome
(`pnpm exec biome check --write <file>`), not Prettier. Full conventions in
`web-app/CLAUDE.md`.

**`pnpm lint:bugs` must pass** (Biome errors + type-aware Oxlint, ~10s; rules in
`.oxlintrc.json`). When it reports a violation, fix it — **do not run the
`oxlint --suppress-all` its error message suggests**: `oxlint-suppressions.json` is empty
and CI fails if it grows. Where the code is right and the rule is not, say so at the site:
`// oxlint-disable-next-line typescript/<rule> -- <why>`.

## Database & Runtime

- **DB**: there is no embedded Postgres — `oxy serve` refuses to boot without `OXY_DATABASE_URL`.
  `oxy start` runs one in Docker (via `bollard`, not docker-compose): container `oxy-postgres` on
  `localhost:15432` (postgres/postgres, db `oxy`), volume `oxy-postgres-data`, and sets the URL
  for its own process only; `--clean` for a fresh slate. It also runs a local Airhouse
  (`oxy-airhouse-{cp,dp,minio}`, admin `localhost:8080`, wire `localhost:5445`, catalogs in
  `oxy-postgres`) where workspace data lives, as in the cloud; `--no-airhouse` skips it. Migrations run on startup
  (`cargo run --bin migration` to force). Entities in `entity`, migrations in `migration`.
- **Local development runs the production path** — `oxy serve --enterprise`, or `oxy start`
  for a Docker-Postgres dev box. Use it for tests, demos, role-split, S3/worker-fleet, and
  anything production-shaped. (The old `--local` no-auth mode is removed.)
- **A dev box is cloud mode with non-prod secrets**, so it is indistinguishable from prod by
  `ServeMode` — never gate dev behavior on `ServeMode::Local` or on error heuristics.
  Concretely: `ctx.email.send` hits real SES, so set `OXY_APP_EMAIL_LOCAL_TEST=1` (and
  `MAGIC_LINK_LOCAL_TEST=true`) to preview the rendered email in the browser instead of
  sending. Both are in `.env.example` — which is the only `.env*` file that may be committed.
- **Org data never goes in Oxy's Postgres, and its shape picks the store.** Facts and history →
  the workspace's Airhouse (`ctx.airhouse`); records an app edits → org OLTP (`ctx.oltp`); files →
  `ctx.storage`; customer warehouses are read-only. Every table a migrator creates must be placed in
  `crates/composition/workspace-runtime/tests/integration/data_placement.rs`, which fails the build otherwise. Invoke the
  `oxy-data-placement` skill; rule and backlog: `internal-docs/data-placement.md`.

## Authorization

Every authorization decision goes through **`oxy-authz`** (`crates/kernel/authz`) — one exhaustive
`match` in `allows()` that states every authority ring. Note the neighbouring crate
`oxy-authn` is *authentication*; they are not interchangeable. Full guide:
`crates/kernel/authz/CLAUDE.md`.

- **Never decide access by hand.** No `matches!(role, Owner | Admin)` in a handler, no
  reading `OXY_OWNER` / the `app_admins` table. Take a `role_guards::*` extractor (there
  are 9), or call `oxy_access::enforce_guard(..)`. `crates/tooling/guards/tests/integration/authz_boundaries.rs`
  **fails the build** otherwise — its allowlist is a backlog, not an exemption list.
- **Platform standing** (`is_owner` / `is_app_admin`) is read **only** by
  `oxy_access::globals`: one door for a decision, one for a flag to display.
- **The crate owns the model; the app owns fact-loading** (`oxy_access::loader`) —
  loading needs DB primitives, so it can't live in the crate. Keep `oxy-authz` on `uuid`,
  `tracing`, `async-trait`, `thiserror`, `chrono`, `serde`, `http` (`[kernel.only]`): no DB, so the model tests without one.
- **Decisions are `existing_allow && allows(..)`**, so the model can only ever *subtract*
  and a mis-modeled ring cannot open a hole. Pass the **real** shipped check as
  `existing_allow` — it's the oracle the differential tests use, not ceremony.
- A new `Action` needs a `Ring` (the compiler enforces it) **and** a differential case.
  Reuse a ring rather than inventing a synonym.

Two engines were evaluated and rejected (Cedar — adopted then removed; Casbin). The
reasoning is in `crates/kernel/authz/src/lib.rs` and the design doc — read it before proposing a
third. Policy-as-data is an explicit non-goal; that's the requirement that pays for an engine.

## Product Context (Web UI)

@product-context.md

## Backend Architecture

@internal-docs/backend-architecture.md

## Project Skills (invoke, don't rederive)

These encode decisions already made and argued. When the work matches, **invoke the
skill** rather than reasoning it out again — its `SKILL.md` carries the full contract.

| Skill | Governs — invoke when… | Non-negotiable |
| ----- | ---------------------- | -------------- |
| `oxy-scaling-design` | multi-instance / worker fleet / lease table / `OXY_ROLE` / stateless serve | code-first is sacred; git is source of truth; task-claim ≠ workspace-ownership (two leases) |
| `oxy-task-spec-default` ² | background work in `crates/server/src/` or a `crates/api-*` handler (`tokio::spawn`, periodic loops, LLM calls, clones >5s) | new long-running work is a `TaskSpec` in `agentic_task_queue`, **not** a spawn in an HTTP handler |
| `oxy-compile-boundary` | new `.foo.yml` file type, or any per-request read that walks the workspace FS | every workspace artifact is a `*_definitions` Postgres row keyed by `revision_id`, not an FS read |
| `oxy-route-classification` ² | add/move a route under `crates/server/src/router/`, or a handler touching disk/`.git`/state dir | FS-touching routes MUST be `IdeOnly` in `role_manifest.rs`; persisted-data reads MUST stay `FleetOk` |
| `oxy-customer-apps-perf` ¹ | add/move a `/customer-apps/**` route or custom-app data endpoint; any per-request read on that hot path | serving routes need Cache-Control + SSE-safe compression; result caches keyed `project_id`-first, read after auth gates, honor `?refresh` |
| `oxy-run-and-verify` | verify a change in the running app, seed data, sign in as a persona, screenshot a feature or reproduce a UI bug; sign a browser in to dev / staging / prod | never `--local`; `just up`, not hand-started servers (the one exception is a remote Crabbox box, where `crabbox-remote-build` starts the app with `scripts/crabbox/run-app.sh`); sign in by persona (`/dev-login?as=`), never by editing env; on a deployment, `oxyc login-link`, never the provider's page |
| `oxy-data-placement` | a new table or migration, a webhook/ingest that stores org data, a custom-app data surface, a failing `data_placement` test | org data never in Oxy's Postgres; the shape picks the store (facts → Airhouse, records → org OLTP, files → storage); customer warehouses read-only; OLTP store provisioning stays manual (an app environment's branch of it is lifecycle-managed) |
| `oxy-custom-app-testing` ³ | any change to a custom app (`customer-apps/`, an app repo), or to a `ctx.*` host op in `crates/custom-apps/host/` | every feature touched gets a verdict (runs / held / captured / refused / not testable here) proved in a sandbox of its own; each check seen to fail; the table goes in the report |
| `oxy-roadmap` | a PR that adds or changes product behaviour, a failing `roadmap` status, editing `internal-docs/platform-roadmap.md`, picking a line id, `Roadmap:` trailer | the trailer is the link, so the doc never cites a PR; a PR edits a line only to start, land, add or reword it; the summary is regenerated, never hand-edited; ids are pinned, never renamed |

PRs that violate the right-hand column should be challenged through the matching skill.

¹ **Scoped to `crates/custom-apps/api-serve/`** (`crates/custom-apps/api-serve/.claude/skills/`,
symlinked into `crates/custom-apps/api-agent/`): Claude Code loads a nested skill the first time
it reads or edits a file under that directory, not at startup, so read a
`crates/custom-apps/api-serve` file (the `/customer-apps` serving routes live there) before
reaching for it; it is invoked as `/crates/custom-apps/api-serve:<name>`. It was
`crates/api-custom-apps`' until custom-apps split C7 cut the serve surface out, and `crates/app`'s
until decompose DEL deleted that crate (2026-11-25).
Area-only skills live next to their area this way (`web-app/.claude/skills/` too) so they cost
no context elsewhere. The platform skills in `sdk/cli/skills/` are symlinked the same way into
the crates that implement them — see `internal-docs/platform-skills.md`.

² **Scoped to `crates/server/`** (`crates/server/.claude/skills/`), the same way: read a
`crates/server` file first; each is invoked as `/crates/server:<name>`.
`oxy-route-classification` moved there with the router assembly (decompose LIFT, 2026-11-23),
and `oxy-task-spec-default` from `crates/app` when decompose DEL deleted that crate
(2026-11-25).

³ **A platform skill, symlinked, not at the root** (`sdk/cli/skills/oxy-custom-app-testing/`):
it loads from `customer-apps/`, `sdk/cli/`, `sdk/typescript/`,
`crates/custom-apps/api-functions/src/custom_apps_functions/`, `crates/custom-apps/isolate/src/`
and `crates/custom-apps/host/`, each the same way, after a file
there is read, and is invoked as `/<that directory>:oxy-custom-app-testing` (for example
`/customer-apps:oxy-custom-app-testing`). Outside those, read its `SKILL.md` directly. App
repos get it through the `oxy` plugin; `oxy-custom-apps` sends every change through it.

**Team plugins** are the `enabledPlugins` in `.claude/settings.json`: `superpowers` and
`frontend-design`. Listing one does not install it; `just claude-setup` does, and a
SessionStart hook names any still missing. Install a personal plugin at user or local scope:
`--scope project` writes that shared file, which is how ten plugins, most never used, got there.

## Docs

**`internal-docs/`** holds the living implementation references and operator runbooks —
the "how a subsystem works and why" you can't grep from code. Consult the matching doc
before working on a subsystem, and fold non-obvious durable facts back in when you ship.
[`internal-docs/README.md`](internal-docs/README.md) is the index; its **Maintenance
policy** is the full contract.

- **Design docs and specs go here**, never `docs/superpowers/specs/`. Prefer an existing
  living doc to a new file.
- **Undated filenames are durable; dated `YYYY-MM-DD-*.md` are ephemeral** snapshots that a
  biweekly workflow distills and prunes — never the lasting home for a fact.

**Brand copy:** never regenerate homepage/positioning/tagline copy from scratch — port it
verbatim or flag marketing. Canonical source is `docs/snippets/positioning.mdx` (mirrored
by `README.md`), gated by `.github/CODEOWNERS`. A docs PR that deletes a landing page or
touches >~50 files must confirm "positioning carried over verbatim".

## Search: three layers, one question each

Three search systems are installed and they overlap. Route by **what kind of question
you're asking**, not by which tool you remember:

| The question | Use | Why not the others |
| ------------ | --- | ------------------ |
| **How does this code relate?** — callers, callees, imports, tests-for, blast radius, execution flows, module structure | **code-review-graph** MCP (`query_graph_tool`, `get_impact_radius_tool`, `get_architecture_overview_tool`) | Precomputed edges. Nothing else here knows "which flows break if I change this". |
| **Review this diff** | **code-review-graph** `detect_changes_tool` + `get_review_context_tool` | Risk-scored and token-bounded; reading the files is the expensive way to the same answer. |
| **What does this code look like?** — call shapes, JSX props, `impl` blocks, "every handler that skips X" | **`ast-grep`** (see below) | The graph indexes symbols and edges, not syntax. A shape query is exactly its blind spot. |
| **Map a big file before reading it** | **`ast-grep outline <f> --view signatures`** | Zero setup, and works on files the graph hasn't indexed yet — a brand-new file, a worktree, `node_modules`. |
| **Where does this string appear?** — literals, config keys, log lines, comments, TODOs | **Grep / Glob** | Text is text. The graph has no node for a string in a YAML file. |

**Grep IS ripgrep and Glob IS fd** — use the tools, not Bash, so results stay capped
and structured (`output_mode`, `head_limit`, `-A/-B/-C`). Shelling out to `rg`/`fd`
buys nothing and loses those. `fzf` is a TTY selector and is useless here.

**Never run `ast-grep` without `--json=compact | jq`:**

```bash
ast-grep -p '<pat>' -l <lang> --json=compact | jq -r '.[] | "\(.file):\(.range.start.line)"'
```

A match is a whole AST node, so `tokio::spawn($$$)` returns every spawned block in
full: 36 call sites in what was `crates/app/src/server/` = **258 KB** raw, vs 4.5 KB for
`rg -n` and 2.5 KB filtered. Filtered it's the cheapest of the three; raw it's a
context bomb. Same shape for `outline`: `world_model_graph/handlers.rs` is 117 KB,
its outline 624 bytes.

**Graph freshness.** `.code-review-graph/` (gitignored, ~370 MB) is built at a
commit; a `PostToolUse` hook runs `code-review-graph update --skip-flows` after
edits, so symbols stay current but **flow and community data lag until a full
`update`**. If a graph answer contradicts the code in front of you, the code wins —
re-check with ast-grep or Grep and run `code-review-graph update`.

Skills: `explore-codebase`, `review-changes`, `debug-issue`, `refactor-safely` drive
the graph; `ast-grep` and `ast-grep-outline` carry pattern syntax. Invoke them rather
than guessing tool names or metavariable syntax.

> A generated block below may say "**ALWAYS** use the graph BEFORE Grep/Glob/Read".
> It is written by `code-review-graph install` and doesn't know the other two tools
> exist. **The table above supersedes it** — the graph is first for *relationship*
> questions, not for all of them.


<!-- code-review-graph MCP tools -->
## MCP Tools: code-review-graph

Routing for these tools lives in **"Search: three layers, one question each"** above,
alongside the two other search systems this repo has — read that, not this stub.

Everything below the marker comment is regenerated by `code-review-graph install`.
If a rerun replaces this stub with the stock "ALWAYS use the graph first" text,
that text is wrong here (it can't know ast-grep is installed); restore
this pointer. The tool table it ships is accurate and worth keeping — it's the
*ordering* claim that conflicts.

| Tool | Use when |
| ------ | ---------- |
| `detect_changes_tool` | Reviewing code changes — gives risk-scored analysis |
| `get_review_context_tool` | Need source snippets for review — token-efficient |
| `get_impact_radius_tool` | Understanding blast radius of a change |
| `get_affected_flows_tool` | Finding which execution paths are impacted |
| `query_graph_tool` | Tracing callers, callees, imports, tests, dependencies |
| `semantic_search_nodes_tool` | Finding functions/classes by name or keyword |
| `get_architecture_overview_tool` | Understanding high-level codebase structure |
| `refactor_tool` | Planning renames, finding dead code |

Start with `get_minimal_context(task=...)` and `detail_level="minimal"` — the
generated skills set a budget of ≤5 calls and ≤800 output tokens per task.
