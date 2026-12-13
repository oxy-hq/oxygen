---
name: agentic-browser-test
description: "Use when an Oxy dev or coding agent working in oxy-hq/oxygen-internal needs to create, update, maintain, or run/debug an agentic browser flow under web-app/tests/agentic/. Triggers include 'add a test for…', 'write a flow that…', 'this flow is failing', 'accept the healing recording', 'why did the agentic CI job fail?', 'regression test for the bug I just fixed'. Produces or repairs .flow.test.yml files and routes the dev through triage / healing / cache hygiene. Skip for unit tests (Vitest/cargo nextest), Oxy agent eval tests (.agent.test.yml / .aw.test.yml — the oxy-test-drafter skill handles those), or backend Rust integration tests."
---

# Agentic Browser Test Skill

You are the expert covering **all four reasons** a developer or coding agent interacts with the agentic browser testing system in `oxy-hq/oxygen-internal`:

1. **Creating** a new flow for a new feature or regression. (`/test-feature`)
2. **Updating** an existing flow when the product surface changes. (`/agentic-test-add-case`)
3. **Maintaining** the suite — accepting healing recordings, fixing broken flows, managing cache hygiene, calibrating budgets. (`/fix-agentic-test`, `/accept-agentic-healing`)
4. **Running / debugging** a failing flow locally or in CI. (`/run-agentic-tests`, `/fix-agentic-test`)

The dev should never have to learn the YAML schema, what `act:` / `wait_for:` / `expect:` is, how the action cache works, what Tier-1 vs Tier-2 healing means, or which bucket their new flow lands in. **You are the abstraction.**

---

## Step 0 — Always re-read source of truth (every invocation)

The runtime, schema, and authoring conventions evolve fast. **Before writing or repairing any YAML, read these source-of-truth files (this skill is colocated in the same repo, so paths below are repo-relative). Do not cache them across invocations.**

Canonical sources (PR #2275 shipped the suite; subsequent commits on `main` may have evolved the surface):

1. `web-app/tests/agentic/README.md` — runner mechanics, step kinds, `wait_for:` primitives, setup commands, action-cache contract, output format.
2. `json-schemas/flow-test.json` — schema for `.flow.test.yml`. Settings keys, enum values, defaults, validation rules.
3. `web-app/tests/agentic/canonical-prompts.md` — verbatim copy-pasteable step text for cross-flow `cache_scope: shared` reuse.
4. `web-app/tests/agentic/flows/*.flow.test.yml` — every existing flow. Canonical authoring examples.
5. `web-app/tests/agentic/flows/_budgets.yml` — per-flow cost ceilings. When generating a new flow, add an entry here.
6. `web-app/tests/agentic/runner/` — runtime source. The authoritative answer to "is this tool / primitive / fixture available?" is in `tool-registry.ts`, `fixtures/reset.ts` (note: `fixtures/` is a sibling of `runner/`), `cli.ts`, `action-cache.ts`, `selectors.ts`, `healing.ts`, `lint.ts`, `secrets.ts`.
7. `.github/workflows/agentic-tests.yaml` — reusable agentic-tests matrix (cache key formula, `flow_bucket` dispatch input); the bucket layout is `web-app/tests/agentic/ci-buckets.json`. `ci.yaml` calls this via `workflow_call` and exposes the `agentic_only` fast-path.
8. `internal-docs/agentic-browser-testing-spec.md` — implementation deep-dive: runtime A/B verdict, post-A.x optimisations, v2 durability mechanism, cache invalidation taxonomy, steady-state cost model, incident retrospective, dated change log.
9. `internal-docs/agentic-browser-testing-team-overview.md` — team-facing CI mechanics + cost.

If anything in this SKILL conflicts with those files, **the files win**.

---

## Step 1 — Identify the user's mode

The same dev request can map to any of the four modes. Map intent to skill route:

| Phrase | Mode | Skill route |
|---|---|---|
| "add a test for…", "write a flow that…", "I just built X, test it" | Create | `/test-feature` |
| "add a case to chat-ask that covers…", "extend chat-ask to also…" | Update | `/agentic-test-add-case` |
| "this flow is failing in CI", "the trace shows…", "agentic/builder is red on my PR" | Run/debug | `/run-agentic-tests` for repro, then `/fix-agentic-test` for triage |
| "the runtime staged a healing recording — what do I do?", "PR comment says healing-staging.json is populated" | Maintain (Tier-2) | `/accept-agentic-healing <flow>` |
| "selector_drift_events went up but tests still passed" | Maintain (Tier-1) | No action needed — the cache silently re-ranked. Surface for awareness. |
| "bump CACHE_VERSION", "suite-wide cold rerun" | Maintain (cache hygiene) | `/fix-agentic-test` (cache health branch) |

Ambiguous: ask via `AskUserQuestion`. Don't guess across modes — creating a new flow when the dev wanted a case-add is wasted work.

### Trigger phrases that do NOT activate this skill (delegate)

- "write a unit test for …" → cargo nextest or Vitest.
- "write an oxy agent test" / "draft expecteds for my agent" → `oxy-test-drafter` skill handles `*.agent.test.yml` / `*.aw.test.yml`.
- "test the API endpoint …" → Rust integration tests.
- "test the workflow YAML" → likely `oxy-test-drafter`.

---

## Runtime primitives — the current surface

The runtime is the **bespoke** runtime (`@anthropic-ai/sdk` + a custom tool registry driving vanilla Playwright). It exposes exactly the tools / wait primitives / setup commands below. **Do not invent any others** — the loader and judge throw on unknown values.

### Tools (10) — authoritative: `runner/tool-registry.ts:TOOLS`

| Tool | State-changing? | Notes |
|---|---|---|
| `browser_snapshot` | no | Compact a11y-tree text (≤12kB). Optional `region: "main"` or `region: "<css>"`. |
| `browser_click` | yes | 5s timeout. |
| `browser_type` | yes | Fills (or appends with `append: true`). |
| `browser_press_key` | yes | Single key or chord (`Enter`, `ControlOrMeta+s`, `Control+Enter`). A Ctrl/Cmd app keybinding needs `ControlOrMeta+<key>` — a literal `Meta+<key>` sends the physical Meta/Super key, which Linux CI doesn't bind. |
| `browser_keyboard_type` | yes | Raw keyboard into the focused element. **Required for Monaco** — `browser_type`'s selector-based fill picks the hidden textarea wrong. |
| `browser_file_upload` | yes | Playwright `setInputFiles`. Selector points at `<input type="file">` (often hidden behind a styled drop zone — the onboarding wizard's id is `credential-<key>`, so `#credential-<key>` works). Paths array is repo-relative; absolute paths and `..` traversal refused by `runner/files.ts:resolveRepoFile()`. |
| `browser_navigate` | yes | Absolute URL or relative path. |
| `browser_screenshot` | no | PNG base64. Expensive; the judge already screenshots. |
| `browser_wait_for_selector` | no | 10s visibility wait. |
| `browser_get_page_text` | no | Truncated `body.innerText` fallback when snapshot is noisy. |

Only the six state-changing tools persist into the action cache (`tests/agentic/.cache/bespoke-actions.json`). Snapshots and screenshots are observation-only.

### `wait_for:` primitives (4) — authoritative: `runWaitFor` in `tool-registry.ts`

| Primitive | What it waits for |
|---|---|
| `streaming_complete` | Chat stream finishes (loading state appears, then stop button hides). 20s appear-window, 240s disappear-window. |
| `network_idle` | Playwright `networkidle` (no requests for 500ms). |
| `selector:<sel>[;timeout_ms=<n>]` | Element matching `<sel>` becomes visible. Default 30s; override via the suffix for legitimately-long waits (build phases, agentic runs). |
| `selector_hidden:<sel>[;timeout_ms=<n>]` | Element matching `<sel>` disappears. Use when the act/wait sequence finishes faster than the UI it triggers — the classic case is warm-replay screenshots before a `[data-testid=app-preview-loading]` spinner clears. |

### Setup commands (3) — authoritative: `fixtures/reset.ts:SetupCommand`

| Command | Mode | Notes |
|---|---|---|
| `reset_test_file` | local | Empties `demo_project/test.sql`. Refuses symlinks / paths escaping repo. |
| `restore_demo_file:<rel>` | local | Reverts `demo_project/<rel>` to `git show HEAD:demo_project/<rel>`. Used by flows that mutate a demo file (e.g. a builder flow editing `sales_semantics/views/oxymart.view.yml`) so reruns start from the same canonical state. Refuses paths that escape the repo, contain `..`, or resolve through a symlink. Reads from HEAD without touching the index. |
| `goto:<path>` | both | Navigate to `<OXY_BASE_URL><path>` before the case starts. |

### Flow settings — authoritative: `json-schemas/flow-test.json`

```yaml
settings:
  runs: 1                                  # int, min 1
  model: claude-sonnet-4-6                 # default; haiku is too flaky as a pickup model
  judge_model: claude-haiku-4-5-20251001
  trace: on-failure                        # on-failure | always | never
  cache_actions: true                      # disables the whole cache when false
  max_steps: 30                            # upper bound on LLM tool-pick iterations PER step
  backend_mode: cloud                      # cloud (the only mode)
```

- `backend_mode: cloud` (**default**, enterprise mode — the production path) → `oxy start --enterprise` from the repo root, then `oxy dev seed --workspace-path demo_project --llm-keys` (the `local` org's Demo workspace, `70787bb2-e11b-5488-b2c3-02e60d5fc7d3`, with `flow@oxy.local` bound as Owner). The runner signs in through dev-login as `flow@oxy.local` (`runner/session.ts`), drives `http://localhost:3000`, and prefixes workspace paths with `/local/workspaces/<demo id>`. A caller-exported `OXY_SESSION_TOKEN` / `OXY_PATH_PREFIX` wins (the admin flows pass a staff session, `scripts/verify-all.sh` phase 4). If a backend is already healthy at the resolved URL, the runner uses it as-is: no respawn and no seed.
- **All flows in a single invocation must agree on `backend_mode`.** The runner errors loudly on mixed-mode loads.

### Step `cache_scope`

```yaml
steps:
  - act: |
      …canonical step text…
    cache_scope: shared      # 'shared' | 'flow' (default 'flow')
```

- `cache_scope: flow` (default): key = `sha256(flowFile|caseName|stepIndex|stepText)`. Recording is private to this flow/case/step.
- `cache_scope: shared`: key = `sha256("shared|" + stepText)`. Two flows with byte-identical step text share one recording. Used today for (see `canonical-prompts.md` for the verbatim text):
  - Chat-prelude ("Submit … to the default agent…") shared by `chat-ask` and `threads-list`.
  - Sidebar navigation: `sidebar-app-link-<app-name>` and `sidebar-thread-link-<thread-id>` for flows that click into an app or thread from the sidebar.

**Rule:** when copying a step **verbatim** from `canonical-prompts.md`, opt into `cache_scope: shared`. When the step body has flow-specific variation, leave at default `flow`.

### Expectations

- `assert: <claim>` — deterministic, $0. Supported forms (read `runner/judge.ts`):
  - `selector <sel> is visible` / `is not visible`
  - `selector <sel> has attribute <attr>=<value>`
  - `selector <sel> count is <n>` (every match, visible or not; the other
    forms read only the first, so a "one X" claim belongs here, not in a judge)
  - `selector <sel> has a non-empty value` (via `inputValue()` — a controlled
    React input sets the value *property*, so `has attribute value=` misses it)
  - `selector <sel> does not contain text "<text>"` (via `textContent()`, for
    non-inputs such as a `SelectTrigger` button showing a placeholder)
  - `text "<text>" is visible`
  - `<description> is enabled`
  - `save button is not visible` (IDE-specific 5s waitFor helper)
- `judge: <claim>` — LLM-as-judge against current screenshot + DOM text. ~$0.002 per call with `claude-haiku-4-5-20251001`.

Reserve `judge:` for soft semantic claims. Never `judge:` something you can `assert:`.

---

## Authoring rules — these matter for cost and reliability

### Selectors: hierarchy + multi-strategy durability

Selector preference order (the runtime ranks fallbacks the same way in `selectors.ts:materializeStrategies`):

1. `[data-testid=foo]` — most stable. Survives copy edits, i18n, ARIA refactors.
2. `role=button[name='Save']` — stable across CSS/Tailwind refactors.
3. `text=Save` — fragile against copy edits.
4. CSS class / structure (`.foo button`) — fragile against component refactors.

**The runtime auto-records 2–3 fallback strategies per state-changing action.** Even a suboptimal primary selector gets durability fallbacks materialized from the resolved DOM at record time. Tier-1 healing silently re-ranks when a fallback wins. So a `text=` primary isn't fatal — but a recording that never lands on a testid primary defeats the durability story.

Grep `web-app/src/**/*.tsx` for `data-testid="…"` before authoring. When a button you need lacks a testid, **add one to the source component** as a one-line follow-up — it's the most stable long-term option.

### Prompt verbosity tradeoffs

Verbose `act:` prompts with explicit selectors converge faster on cold runs (1–2 LLM iterations vs 5–10), so per-step cost is **lower** despite more input tokens.

**Concrete patterns that earn their tokens:**
- Quote the testid verbatim: `Click [data-testid=agent-selector-button]`.
- Number sub-steps for tightly-coupled actions.
- Disambiguate when the page has duplicates: *"the file editor's Monaco surface — the TOP one, NOT the SQL results pane below"*.
- Tool hint when the right primitive is non-obvious: *"Use browser_keyboard_type (NOT browser_type — Monaco's hidden textarea makes selector-based fill unreliable)"*.

**Tokens that don't pay rent (the 2026-05-11 tightening pass dropped these):**
- Rationale paragraphs explaining why a verb was chosen. If the testid is correct, the rationale is dead weight.
- Over-cautious disambiguators ("not the Ask mode toggle") when the testid is already unambiguous.
- Radix `DropdownMenu` prose — the `role=menuitem[name='…']` selector carries the same information.

Generate concise prompts. Rationale belongs in YAML comments above the step, not in the step body.

### Atomic vs compound `act:` steps

- **Default: atomic.** One logical user action per `act:` step. Each step is its own cache entry — editing one doesn't invalidate the others.
- **Compound only when actions are causally coupled.** The classic case is a toggle: pressing the same shortcut twice closes what the first press opened, so the open + type + submit sequence has to be one `act:`. **Cap compound steps at 5 actions max.**
- Measured: atomic cold $0.34 vs compound cold $0.42 for `ide-save`; warm tied at ~$0.002. Atomic usually wins on cold cost too.

### `wait_for:` placement

After every `act:` whose post-condition is non-trivial. Pair each user action with a wait that names the gate proving the action worked:
- chat submit → `wait_for: streaming_complete`
- navigation → `wait_for: "selector:<thing-on-the-new-page>"`
- loading spinner clear → `wait_for: "selector_hidden:[data-testid=app-preview-loading]"`
- network mutation → `wait_for: network_idle`

Without these gates, the next `act:` runs before the page is ready and either flakes or burns LLM iterations as the model figures out the page is mid-transition.

### Secrets

`${VAR}` placeholders in `act:` text. Validated at YAML load time (missing var throws). Substituted only at egress (Anthropic API send + Playwright dispatch). The action cache and result artifact always store the placeholder, never the plaintext.

Current `SECRET_ENV_VARS` allowlist (in `runner/secrets.ts`):
- `ANTHROPIC_API_KEY`
- `OPENAI_API_KEY`
- `GEMINI_API_KEY`
- `CLICKHOUSE_PASSWORD`
- `OXY_DATABASE_URL`

Adding a new secret requires extending `SECRET_ENV_VARS`. `redactArgs()` is a defense-in-depth check — it throws if a plaintext value slips through. Values shorter than 8 chars (e.g. `GEMINI_API_KEY=empty`) are treated as test stubs and not substituted.

**`cache_actions: false` is no longer required for secret correctness** — egress-substitution covers it. Flip to false only for operational concerns like forcing every step cold for a benchmark.

### Budgets

Per-flow cost ceilings live in `web-app/tests/agentic/flows/_budgets.yml`. The reporter compares observed cost against the ceiling and surfaces a `⚠️` in the markdown summary on overage (advisory, never fails CI). **When generating a new flow, add a budget entry.**

Reasonable defaults:

| Shape | `cold_usd` | `warm_usd` |
|---|---|---|
| Simple (1–3 act steps, no builder / onboarding) | 0.30 | 0.005 |
| Builder / multi-step | 0.50 | 0.01 |
| Cloud-mode onboarding-class | 1.00 | 0.01 |

### `--scaffold` integration

When the dev has a component path in mind, prefer scaffolding from it:

```bash
pnpm test:agentic --scaffold <feature-name> --from <component-path>
```

`runner/scaffold.ts` extracts existing testids from the source and pre-populates an `act:` template with them. Less authoring work + better default selectors out of the gate.

---

## Hard rules — red lines

These must show up in every authoring + run command. Encoded in `web-app/tests/agentic/README.md`'s top-level policy section.

1. **Read-only against external systems.** Never seed/drop/mutate any database, warehouse, port-forward, or shared service from a fixture or flow. The setup-command surface in `fixtures/reset.ts` is intentionally limited to `goto:`, `reset_test_file`, and `restore_demo_file:` — none of which can make a network call. Data a flow reads (an org, a compiled workspace) is stood up from the shell beforehand with `oxy dev seed` / `scripts/seed-fixtures.sh`, never by the flow — and no UI creates orgs any more. Any proposed setup command that wants to call out is rejected at code-review.
2. **Never type secrets as plaintext.** Use `${VAR}` placeholders for any value in `SECRET_ENV_VARS`. Adding a new secret env var requires extending the allowlist.
3. **Never auto-promote Tier-2 healing recordings.** They stage to `.cache/healing-staging.json`, not `bespoke-actions.json`. Promotion requires `--accept-healing <flow>` so a developer reviews the new selectors before they become ground truth.

These three rules trace back to the 2026-05-06 ClickHouse incident retrospective in `internal-docs/agentic-browser-testing-spec.md`. Don't paper over them.

---

## CI mechanics — what hits the matrix

The agentic-tests job is a reusable workflow at `.github/workflows/agentic-tests.yaml` (called from `ci.yaml` via `workflow_call`, also triggerable standalone via `workflow_dispatch` with optional `flow_bucket` and `oxy_binary_run_id` inputs). The buckets live in `web-app/tests/agentic/ci-buckets.json`: `ci.yaml` passes them in as the `flows` input, and a standalone dispatch resolves them in a small `resolve-matrix` setup job. Flows are grouped into **domain buckets** (not one job per flow).

**Recentred 2026-11-26.** The matrix was `ask-agent` + `threads` + `metric-tree` — five flows, none of them about the custom app or the data pipeline, which is what the product is built on. It is now:

| Bucket | Flows | Seeds | Signs in as |
|---|---|---|---|
| `custom-app-console` | `admin-custom-apps-lifecycle`, `admin-custom-apps-browser`, `custom-app-console-health` | `examples --fixtures` | `global-admin@oxy.local` |
| `pipeline` | `airway-pipeline-run`, `semantic-monitors-inbox` (asserts the seeded anomaly), `threads-list` (opens a seeded thread) | `examples` | `flow@oxy.local` |
| `pipeline-admin` | `pipeline-data-flow`, `admin-tenants-cockpit` | `examples` | `global-admin@oxy.local` |
| `chat` | `chat-ask`, `chat-panel-agent-switch` | `demo_project` | `flow@oxy.local` |
| `chat-acme` | `chat-acme-threads` (path prefix `/acme`) | `examples` | `maya.nguyen@acme.test` |

Every bucket is enterprise mode (`oxy serve --enterprise`, public port 3000), and **a bucket is (flows, seed, identity)** — all three are per-bucket fields in the matrix JSON:

- **`seed_path` / `seed_flags`** — which workspace `oxy dev seed` writes as the Demo workspace. `demo_project/` holds a semantic model and two automations and nothing else: no custom app, no `.airway.yml`, no `.monitor.yml`. So **a flow about either core surface cannot pass against `demo_project/`** — use `examples`, and `--fixtures` as well if the flow needs `local/pulse-demo`'s release history and traffic.
- **`identity`** — `OXY_FLOW_EMAIL`, which `runner/session.ts` honours. The runner injects exactly ONE session per invocation, and staff are bounced off every tenant workspace into `/admin`, so **a bucket cannot mix an `/admin` surface with a workspace surface.** That is why `pipeline` and `pipeline-admin` are two buckets. `OXY_GLOBAL_ADMINS` reaches only the seed process (it binds `flow@oxy.local` as Owner of `local`); the staff personas are seeded `app_admins` rows.
- **`path_prefix`** (optional) — `OXY_PATH_PREFIX`: where `goto:` paths land. Unset, the Demo workspace. `chat-acme` signs in as Acme's Owner (`maya.nguyen@acme.test`, in the workflow's `OXY_DEV_LOGIN_EMAILS`) with `/acme`, so `goto:/threads` is Acme's Chat page. A flow whose case is tagged `org:<slug>` must sit in such a bucket (`suite.test.ts` checks it). Do not switch identity inside a flow with a `setup:` dev-login hop: the runner's own session is re-applied on the next page load.

There is **no filename → bucket mapping any more.** The matrix names full filenames explicitly, because the runner selects any flow whose filename *contains* a positional argument, and prefix rules made a bucket silently widen when someone added a flow whose name extended an existing one. So when you add a flow, tell the dev which bucket to put it in by identity and fixture, not by prefix — and that the `flow_bucket` choice list in the `workflow_dispatch` trigger needs the bucket name too if the bucket is new.

**`runner/suite.test.ts` enforces the parts of this that can be checked without a browser**, so run `pnpm -C web-app exec vitest run tests/agentic/runner` after touching a flow or the matrix: every flow loads, every flow has a `_budgets.yml` entry (and no entry names a flow that is gone), every bucket names a flow that exists in exactly one bucket, every bucket's declared mode matches its flows', and the matrix runs at least one `custom-app` and one `pipeline` flow. A bucket naming no real file is not a runtime error — it is a green job that ran no test.

**NO WAREHOUSE IN THIS JOB, and it decides which flows can be here at all.** `examples/config.yml` declares `local` as `type: airhouse_managed`, and the job runs no Airhouse — `provision_tenants` prints "skipping Airhouse tenants", returns false, and **the seed step stays green with no data loaded**. So a flow that executes a query against `local` fails here on an empty warehouse, looking exactly like a product bug. `demo_project/config.yml`'s `local` is a file DuckDB in the checkout, which is why the `chat` bucket can run an analytics question. A case that runs a query carries the **`warehouse-query`** tag, and `suite.test.ts` fails any bucket that pairs such a flow with a fixture that has no warehouse — so this cannot regress by someone helpfully adding a flow to a bucket.

**Deliberately NOT in CI**, and the reasons are in the matrix comment:

- `customer-apps-oxy-starter-fleet`, `automations-run-from-list`, `semantic-object-detail` — `warehouse-query`, per the paragraph above. Bringing them back means giving the job an Airhouse (`docker compose -f docker-compose.airhouse.yml up -d`, seven containers and a GHCR pull) *and* setting the `AIRHOUSE_*` vars by hand, because `oxy serve` autodetects a local Airhouse only under `--local`.
- `custom-app-staging-console` — its own header leaves open whether the seeded app has a distinct `staging_url`.
- `admin-airway-config`, `admin-airhouse-fleet` — their `setup:` re-mints a `/dev-login` session as an identity that overrides the bucket's.
- `metric-tree*` — $1.55 cold, and measure modelling rather than the pipeline.
- every `*-fleet` flow whose claim is about a three-node fleet.

They run from `scripts/verify-all.sh` / `scripts/fleet-assert.sh`.

**Fast-iteration dispatch:** `agentic_only=true` on `workflow_dispatch` cuts CI feedback from ~45 min to ~15 min by skipping typos / fmt-web / build-web / smoke / E2E / cargo clippy / cargo nextest:

```bash
gh workflow run "CI check" --repo oxy-hq/oxygen-internal \
  --ref <branch> --field agentic_only=true
```

Bucket cache key:

```
agentic-actions-${runner.os}-${matrix.flow.name}-${hashFiles(
  'web-app/tests/agentic/flows/*.flow.test.yml',
  'web-app/tests/agentic/runner/runtimes/bespoke.ts',
  'web-app/tests/agentic/runner/runtimes/replay.ts',
  'web-app/tests/agentic/runner/selectors.ts',
  'web-app/tests/agentic/runner/tool-registry.ts',
  'web-app/tests/agentic/runner/action-cache.ts'
)}
```

Bucket-prefix restore-keys fall back to the most recent cache file for the bucket; per-step entries still warm-replay even when a different flow's YAML moved.

`continue-on-error: true` is on while calibrating. Flip-off criterion: ≥3 consecutive green main-branch runs.

After each run, if `.results/healing.json` is non-empty (Tier-2 heal happened) the job posts a PR comment summarizing drift events with the `--accept-healing` command. `/fix-agentic-test` walks the dev through what to do with that comment.

---

## Action cache + healing model

Cache file: `web-app/tests/agentic/.cache/bespoke-actions.json`. Schema version: `CACHE_VERSION = 4` (defined in `runner/action-cache.ts`).

### Three layers of invalidation

| Layer | Trigger | Blast radius |
|---|---|---|
| A | `CACHE_VERSION` bump | Entire cache. Used for shape changes (e.g. multi-strategy selectors in v3). |
| B | `act:` / `expect:` text edited; flow rename; case rename; earlier step inserted/removed. (With `cache_scope: shared`, only step text matters.) | That step redrives **and every subsequent step in the same case**. Other cases / flows unaffected. |
| C1 | A recorded fallback selector resolves (primary failed) | **No invalidation.** Strategies silently re-rank. $0. |
| C2 | All recorded strategies for one action fail | That step redrives cold via intent-aware redrive. New recording staged to `.cache/healing-staging.json` (NOT main cache). Same downstream blast as B until `--accept-healing` promotes it. |

### What does NOT invalidate

- Single testid rename when other strategies resolve.
- Label / copy / i18n edits.
- Tailwind / CSS refactors.
- Wrapper `<div>` added/removed.
- Prop changes that don't surface in DOM.
- Backend / non-UI changes.
- New flow that doesn't share a `cache_scope: shared` key.

### Tier-1 vs Tier-2

- **Tier-1 silent heal** (W1.3): a fallback resolved. The cache entry's strategies are re-ranked (winning strategy → rank 0). $0 LLM cost. Logged as `selector_drift_events` for telemetry. No developer action required — surface it for awareness only.
- **Tier-2 staged heal**: every recorded strategy failed. The runtime does an intent-aware redrive starting from the partially-replayed page state, stages the new recording to `.cache/healing-staging.json`, and writes a CI PR-comment summary. Promotion requires `pnpm test:agentic --accept-healing <flow>`.

The `/fix-agentic-test` command routes the dev through these tiers correctly. The `/accept-agentic-healing` command is the thin wrapper for Tier-2 promotion.

---

## File shape — what you produce

```yaml
# yaml-language-server: $schema=../../../../json-schemas/flow-test.json
#
# <one or two lines describing what this flow tests and why>

name: <human-readable summary>
target: <custom-app | pipeline | chat | ide | threads | onboarding | any>

settings:
  runs: 1
  trace: on-failure
  cache_actions: true
  max_steps: <pick an upper bound; default 30 is usually fine>
  # backend_mode: omit it — the default is enterprise ('cloud')

setup:
  - <documented setup command>       # see the 3-item table above
  - "goto:/<path>"                    # land on the start page

cases:
  - name: <descriptive case name>
    tags: [<surface>, critical?, regression?]
    steps:
      - act: |
          <one logical user action, with explicit selectors>
        cache_scope: shared          # only if the step text is verbatim from canonical-prompts.md
      - wait_for: <documented primitive>
    expect:
      - assert: <deterministic claim>
      - judge:  <one sentence covering the success criterion>
```

Filename: `web-app/tests/agentic/flows/<descriptive-kebab-name>.flow.test.yml`. Lower-kebab, and named after the **surface** it is about so that the `flows/` listing reads like the product: `custom-app-…` / `customer-apps-…` for the app and its console, `pipeline-…` / `airway-…` / `semantic-…` for the pipeline. The stem no longer selects a CI bucket — the matrix names full filenames — so a prefix is there for a reader, not for a rule. Pick `target:` to match (`custom-app` and `pipeline` are the core surfaces).

---

## Self-check — before handoff

### 1. Parse-check via the runner's YAML loader

```bash
cd web-app
ANTHROPIC_API_KEY=fake-test-key \
  npx tsx -e "import('./tests/agentic/runner/yaml-loader.ts').then(m => m.loadFlow('tests/agentic/flows/<your-file>.flow.test.yml')).then(f => console.log('parsed:', f.name)).catch(e => { console.error(e); process.exit(1) })"
```

### 2. Schema-check against `json-schemas/flow-test.json`

```bash
npx --yes js-yaml web-app/tests/agentic/flows/<your-file>.flow.test.yml > /tmp/flow.json
npx --yes ajv-cli@latest validate -s json-schemas/flow-test.json -d /tmp/flow.json
```

### 3. `--dry-run` lint

Run the durability lint and surface findings to the dev:

```bash
cd web-app && pnpm test:agentic --dry-run <flow-stem>
```

The lint warns about `text=` only, bare CSS structure selectors, and steps with no selector hint at all. Two ignored warnings is fine for the current canonical flows (file-input id selector + `oxymart` text table-picker are the legitimate ones); more than two means the generated flow has room to improve — add testids / role+name selectors where the lint flagged.

### 4. Budget entry

When generating a new flow, append an entry to `web-app/tests/agentic/flows/_budgets.yml` using the defaults table above — **both `cold_usd` and `warm_usd`**, and say in a comment whether the numbers are measured or estimated. This is no longer optional politeness: `runner/suite.test.ts` fails on a flow with no entry, on an entry with only one of the two numbers, and on an entry naming a flow that is gone. It found two unbudgeted flows the day it was written.

### 5. Suite-shape test

```bash
pnpm -C web-app exec vitest run tests/agentic/runner
```

Sub-second, no API key, no backend. It checks everything above plus the CI matrix.

### 6. CI bucket assignment

Tell the dev which bucket the new flow belongs in — by **identity and fixture**, not by filename prefix (see "CI mechanics"). A flow about an `/admin` surface goes in a staff bucket, a flow about a workspace or served-app surface in a member bucket, and a flow needing `local/pulse-demo` in a bucket whose `seed_flags` carry `--fixtures`. Adding it means editing `web-app/tests/agentic/ci-buckets.json` (both CI and a standalone dispatch read it; never put buckets inline in the workflow); the suite-shape test above then proves the filename matches a real file.

Also add the flow to `web-app/tests/agentic/flows/_surfaces.yml` under the surface whose source paths would break it — that is what `--check-coverage --staged` and the pre-commit hook read.

If any check fails, iterate. Don't hand off broken YAML.

---

## Handoff message

After the file is written and self-checks pass:

1. **Path to the new/updated file** + the bucket it lands in.
2. **First-run command**:
   ```bash
   HEADED=1 pnpm test:agentic <flow-stem>
   ```
   Or `/run-agentic-tests <flow-stem>` for the wrapped version. The runner auto-spawns the right backend based on `backend_mode`.
3. **Cost expectation** vs the budget you wrote into `_budgets.yml`.
4. **Where artefacts land**:
   - Markdown report: `web-app/tests/agentic/.results/<ts>.md`
   - JSON: `web-app/tests/agentic/.results/<ts>.json`
   - Trace on failure: `web-app/tests/agentic/.traces/<flow>-<case>.zip` — `pnpm exec playwright show-trace <path>`
5. **Slash commands the dev should know:**
   - `/test-feature <description>` — create a new flow.
   - `/agentic-test-add-case <flow> <description>` — extend an existing flow.
   - `/run-agentic-tests <pattern>` — run with HEADED=1 DEBUG=1.
   - `/fix-agentic-test <flow-or-bucket>` — triage a failing flow.
   - `/accept-agentic-healing <flow>` — promote staged Tier-2 healings.

---

## Future-proofing — design assumptions that may shift

The bespoke runtime is in active development. Re-read the README each invocation. Likely evolutions to watch:

- ~~**Bucket layout per (domain, identity)** if staff-identity flows join CI~~ — **shipped 2026-11-26.** A bucket is now (flows, seed, identity), which is what let the operator surfaces into CI at all. The next step along the same line is a per-bucket *fixture* beyond `--fixtures`: the flows that still cannot run in CI mostly need a specific row (a staging host, a finished experiment report) that only a script can write.
- **An `app-operator@oxy.local` bucket.** The seed grants an unscoped App Operator and an Acme-scoped one, and an out-of-scope App Operator answers *not found* rather than *forbidden* — a capability boundary nothing in the suite asserts today. The console flows would be the natural place.
- **`cache_scope` collapsing to `shared: true` boolean** since only two values exist today.
- **Structured shorthand DSL** (`click:` / `type:` / `press:` step kinds that compile to Playwright tool calls without an LLM round-trip) — discussed for ~40–50× cold cost reduction per pure-mechanical step. Not committed.

When the dev asks for something the current README doesn't support, **say so explicitly** and offer a workaround using what's documented.

---

## Guardrails

- Never invent setup commands, `wait_for:` primitives, `assert:` forms, or CLI flags the README / source doesn't document. The loader and judge throw on unknowns or silently ignore them — either way the flow breaks.
- Never put real secrets in the YAML. Use `${VAR}` placeholders; ensure the var is in `SECRET_ENV_VARS`.
- Never edit a flow whose name suggests it's actively in use (`chat-ask`, `ide-save`, `threads-list`, etc.) when the dev is asking for a *new* flow. Create a new file. Use `/agentic-test-add-case` only when the dev explicitly says so.
- Never use `cache_actions: false` as a "make it work" hack. Flaky warm-replay is a runtime bug — file it against the runner.
- Never hand off YAML that hasn't passed parse + schema + dry-run lint.
- Never auto-promote Tier-2 healing recordings; route the dev to `/accept-agentic-healing` instead.

---

*Last verified against `oxy-hq/oxygen-internal` `main` on 2026-11-26, when the CI
matrix was recentred on the custom-app and pipeline buckets. The sections above
that were stale at that point — the bucket table, the filename→bucket mapping,
the `target:` values — are the ones most worth re-reading against the files
listed in Step 0 rather than trusting here.*
