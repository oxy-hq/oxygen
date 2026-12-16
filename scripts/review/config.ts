// Every tunable of the PR review pipeline in one place. internal-docs/code-review.md
// explains each choice; change the number there and here together.

import { usd } from "./src/env.ts";
import { parseProofMode } from "./src/proof.ts";
import type { Category, Effort, Lens, Severity, Verdict } from "./src/types.ts";

export { CATEGORIES, SEVERITIES } from "./src/types.ts";

export interface ReleaseRule {
  prefixes: readonly string[];
  authors: readonly string[];
  files: readonly string[];
  versionOnly: readonly string[];
}

export interface RiskArea {
  id: string;
  /**
   * Why a person must approve this area, in a few words (at most 45 characters): it goes
   * in the status line, the review's summary comment and the gate run's summary.
   */
  reason: string;
  paths: readonly string[];
}

export const MARKER = "oxy-review";
export const SUMMARY_MARKER = `<!-- ${MARKER}:summary -->`;
export const STATE_VERSION = 2;

// A human applies it to merge past a failing verdict or an unfinished review. Agents never do.
export const OVERRIDE_LABEL = "review-override";
export const GATE_CONTEXT = "review-gate";

/**
 * The verdicts `review-gate` passes. `Needs changes` and `Blocking` fail it, so a PR cannot
 * merge while the review holds open a finding that changes behaviour. A nit does not hold
 * the merge: it is true but changes nothing a user sees, and it stays on the PR to read.
 *
 * History: until 2026-12-06 only `Blocking` failed, which left a real defect (`Needs
 * changes`) advisory. From 2026-12-06 only `LGTM` passed, and a PR that was otherwise done
 * went red, and cost a push and a review run, over a comment's wording. Since 2026-12-07 the
 * line sits at severity: should_fix and blocking hold, nits do not. Two ways out of a red
 * gate, both already in the loop: fix the finding and push, or dispute it in its thread
 * (the next push re-checks it and a withdrawn finding changes the verdict). A whole review
 * a maintainer judges wrong is still the `review-override` label.
 *
 * Changing this list is a policy change, so it belongs in a PR of its own with the reason,
 * not in a patch that wants a green check.
 */
export const GATE_VERDICTS_PASS: readonly Verdict[] = ["LGTM", "LGTM with nits"];
export const RISK_CONTEXT = "high-risk-approval";
export const ROADMAP_CONTEXT = "roadmap";

export interface RoadmapConfig {
  /** The roadmap doc and the summary derived from it (internal-docs/platform-roadmap.md). */
  doc: string;
  summary: string;
  /** A PR touching one of these carries a `Roadmap:` trailer: a line id, or `none` + why. */
  productPaths: readonly string[];
  /** Files that never count as product behaviour, even under `productPaths`. */
  exemptPaths: readonly string[];
  /**
   * Conventional-commit types whose PR title already declares that no behaviour changes,
   * so a missing trailer is not held against them. `feat`, `fix`, `refactor` and `perf`
   * are not here: those are the PRs the roadmap is about.
   */
  noTrailerTypes: readonly string[];
}

// The `roadmap` status (src/roadmap.ts): every PR that changes code says which roadmap
// line it moves, or that it moves none and why. Code is deliberately wide here and
// `none -- <reason>` is one line, so the cost of the rule falls on the PR that changes
// behaviour, not on the one that does not. The automated review's general pass judges
// whether a `none` is honest.
export const ROADMAP: RoadmapConfig = {
  doc: "internal-docs/platform-roadmap.md",
  summary: "internal-docs/platform-roadmap-summary.md",
  productPaths: ["crates/**", "web-app/src/**", "sdk/**"],
  exemptPaths: [
    "crates/workspace-hack/**",
    "crates/tooling/test-utils/**",
    "crates/infrastructure/telemetry/**",
    "**/tests/**",
    "**/test/**",
    "**/fixtures/**",
    "**/__snapshots__/**",
    "**/*.test.*",
    "**/*.snap",
    "**/*_test.rs",
    "**/*_tests.rs",
    "**/*.stories.*",
    "**/*.md",
    "**/*.mdx",
    // The scaffolds a customer repo is copied from, and anything's CI, are shipped files
    // but not behaviour of the product. Anchored: `sdk/cli/src/template/` is the CLI's own
    // code and `crates/*/src/templates/` holds the agent instructions it ships.
    "sdk/cli/template/**",
    "sdk/create-oxy-app/templates/**",
    "**/.github/**",
    // Manifests, lockfiles and tool config: a version pin or a build setting is not a
    // feature. Not YAML or TOML by extension: the YAML templates under `sdk/cli/skills/`
    // are shipped content.
    "**/Cargo.toml",
    "**/Cargo.lock",
    "**/package.json",
    "**/pnpm-lock.yaml",
    "**/*.lock",
    "**/.cargo/**",
    "**/rust-toolchain.toml",
    "**/clippy.toml",
    "**/rustfmt.toml",
    "**/tsconfig*.json",
    "**/biome.json*"
  ],
  noTrailerTypes: ["chore", "docs", "test", "ci", "build", "style"]
};

// The release PRs prepare-release.yaml opens are not reviewed, and the test is what they
// change, not who opened them or what the branch is called: the release app (a Bot) on
// a release/ branch, touching only these files, and in Cargo files only `version = "…"`
// lines. Anything else on that branch, a commit pushed onto it included, gets a review.
export const RELEASE_AUTOMATION: ReleaseRule = {
  prefixes: ["release/"],
  authors: ["oxyhelper"],
  files: ["CHANGELOG.md", "Cargo.lock", "Cargo.toml"],
  versionOnly: ["Cargo.lock", "Cargo.toml"]
};

// The identity the review workflow posts as (GITHUB_TOKEN). Review state is read only
// from its comments.
export const REVIEWER_LOGINS: readonly string[] = ["github-actions"];

// Accounts that are not people, for the metrics' "approved by a person" count only.
// Comments are a different matter: a bot's reply, rating or dispute counts like anyone's.
export const BOT_LOGINS: readonly string[] = [
  "github-actions",
  "claude",
  "dependabot",
  "oxygen-bot",
  "copilot"
];

// One model per pass. `REVIEW_MODEL` moves them all; the three others override one pass each.
// Uber's best pairing used a different model to grade than to generate, and the structure here
// invites it: nothing a finder says is posted until the verifier has tried to refute it, so a
// cheaper finder trades RECALL for cost and never precision.
//
// Every default is still Opus 5.5, because the obvious cascade does not pay here, and the
// arithmetic is worth keeping so nobody re-derives it. A prompt cache is scoped to the model,
// so a pass on a different model cannot read the prefix another pass wrote -- and since the
// shared schema (src/schemas.ts) the ~32K-token prefix is written once per
// (model, effort) group, not once per pass. Moving the three lenses to Sonnet 5.5 therefore
// buys a half-price lens body (~$0.055 a pass) but splits one group into two, costing a second
// prefix write; measured against the all-Opus round it is worth about $0.11 of a $1.15 round,
// where the shared schema alone is worth $0.295. Roughly a third of the gain, all of the risk.
//
// So the knobs exist and the defaults do not move. What settles any change here is
// `eval/eval.ts` (~$4 a run), which scores recall against golden cases -- not this comment.
// The bigger remaining lever is not the model at all: it is the prefix itself, ~19K tokens of
// which is the CLAUDE.md chain that `settingSources: ["project"]` loads into every pass
// (src/llm.ts). Shrinking that is worth ~$0.19 a round and is a real quality question, since
// those files are the rules a review judges code by.
//
// A model name alone no longer says where the pass calls: `src/provider.ts` resolves a base
// URL and a credential per pass too (`REVIEW_VERIFY_BASE_URL`, `REVIEW_VERIFY_KEY_ENV`), so
// a pass can run on an Anthropic-format third-party endpoint. These stay the defaults, and
// with no base URL set the resolver returns exactly what this table says.
export const MODELS = {
  finder: process.env.REVIEW_MODEL || "claude-opus-5-5",
  lens: process.env.REVIEW_LENS_MODEL || process.env.REVIEW_MODEL || "claude-opus-5-5",
  verify: process.env.REVIEW_VERIFY_MODEL || process.env.REVIEW_MODEL || "claude-opus-5-5",
  recheck: process.env.REVIEW_RECHECK_MODEL || process.env.REVIEW_MODEL || "claude-opus-5-5"
};

// Which system prompt a pass sends. `lean` is purpose-written for reviewing and carries no
// `settingSources`, so the ~18,650-token CLAUDE.md chain is read on demand instead of riding in
// every pass's prefix; `preset` is the `claude_code` agent preamble plus that chain, which is
// what ran until 2026-12-05. The prefix was 54% of a measured round ($0.393 of $0.73 on #5121),
// and this is the half of it that is not tool definitions. `REVIEW_PROMPT_MODE=preset` reverts.
export const PROMPT_MODE: "lean" | "preset" =
  process.env.REVIEW_PROMPT_MODE === "preset" ? "preset" : "lean";

export const EFFORT: Record<"general" | "lens" | "verify" | "recheck", Effort> = {
  general: "high",
  lens: "medium",
  verify: "high",
  recheck: "medium"
};

// USD. A pass is started only once its cap plus `overshoot` is reserved against
// `total`: the SDK checks its cap after each model call, so the call in flight lands on
// top (the largest seen was $0.22). The sum of everything that can run is above `total`
// on purpose: lenses that do not fit are skipped and named, not run over budget.
//
// Every cap is env-tunable, not just `total`, because `maxBudgetUsd` is enforced on the
// SDK's OWN cost figure -- and that figure is `costBasis: "unknown"` for a model name it
// has no price for, which its `modelUsage` entry documents as "a guess at the default
// model's rate". So a pass pointed at a cheaper provider (src/provider.ts) is capped as if
// it were Opus: it stops after a quarter of the work it was paid to do, and a pass cut off
// early looks exactly like a model that could not find the bug. Raising its cap by the
// price ratio is the fix until the figure can be trusted.
export const BUDGET = {
  total: usd(process.env, "REVIEW_BUDGET_USD", 6),
  general: usd(process.env, "REVIEW_GENERAL_BUDGET_USD", 2.0),
  lens: usd(process.env, "REVIEW_LENS_BUDGET_USD", 0.75),
  verify: usd(process.env, "REVIEW_VERIFY_BUDGET_USD", 1.0),
  recheck: usd(process.env, "REVIEW_RECHECK_BUDGET_USD", 0.5),
  // What the verify pass may spend on writing proof tests, on top of its own cap and carved
  // out of `total`, never added to it. Reserved only when the proof mode is not `off`.
  proof: usd(process.env, "REVIEW_PROOF_BUDGET_USD", 0.5),
  overshoot: usd(process.env, "REVIEW_OVERSHOOT_USD", 0.25)
};

// Proof runs (internal-docs/code-review.md, "Proof runs"): the verify pass may run one test in
// a disposable sandbox pod to reproduce a finding. `off` (the default, and what any unknown
// value means) leaves the round exactly as it was; `observe` runs, records and shows the proofs
// and changes no verdict; `promote` also lets a reproduced uncertain finding count as confirmed.
export const PROOF_MODE = parseProofMode(process.env.REVIEW_PROOF);
export const PROOF_MAX_PER_ROUND = 3;
export const PROOF_TIMEOUT_MS = 600_000;
export const PROOF_CLAIM_WAIT_MS = 60_000;
// Proofs end this long after the round starts (REVIEW_PROOF_DEADLINE_MS): the review job is
// killed at 30 minutes (45 with proofs on, claude-review.yaml), and one proof can take 20+
// (a head run and a merge-base run of PROOF_TIMEOUT_MS each, plus staging).
export const PROOF_DEADLINE_MS = usd(process.env, "REVIEW_PROOF_DEADLINE_MS", 18 * 60_000);

// A round's second and third lens start when the first lens's response begins arriving,
// so they can read its prompt prefix from the cache instead of each writing ~30K tokens
// (round.ts, waitsFor). This caps the wait when that response is slow to come.
export const STAGGER_MAX_WAIT_MS = 20_000;

// Tokens the model is told it has (the SDK's task budget), so a large diff ends with
// findings and a "not reviewed" list instead of being cut off by the dollar cap.
export const TASK_TOKENS = { general: 400_000, lens: 150_000, verify: 200_000, recheck: 100_000 };

export const MAX_LENSES = 3;
// From this many review rounds that each added findings (the current one among them),
// the summary asks the author to step back rather than patch the next flagged line.
export const STEP_BACK_ROUNDS = 3;
// Incident-checklist items (checklist.ts) the general pass is given at most. They cost
// prompt lines, not a pass, but a long list dilutes each item.
export const MAX_CHECKLIST = 6;
export { CHECKLIST } from "./checklist.ts";

// The written rules a review judges code by. When a PR edits one, every pass is told to
// judge the code by the merge base's copy: a change must not grade itself by a rule it
// rewrites. Only the internal docs the prompts enforce as rules: most PRs update some
// other doc to describe what they ship, and that is not rewriting a rule. Add a doc here
// when a lens starts enforcing it.
export const RULE_FILES: readonly string[] = [
  "**/CLAUDE.md",
  "**/AGENTS.md",
  "**/.claude/skills/**",
  "product-context.md",
  "internal-docs/{architecture-review-checklist,backend-architecture,compile-boundary,customer-apps-performance,data-placement,domain-boundaries,revert-safe-migrations,roles-and-authorization,task-spec-registry}.md"
];
export const MAX_FINDINGS_PER_PASS = 12;
export const MAX_NITS = 3;
export const MAX_INLINE = 8;
export const LARGE_PR_LINES = 1000;
export const PR_BODY_CHARS = 6000;

// Uber's finding: readability and style comments rate worst. They are not posted.
export const SUPPRESSED_CATEGORIES: readonly Category[] = ["style"];
// Minimum finder confidence to keep a finding, by severity. Tune from the weekly report.
export const MIN_CONFIDENCE: Record<Severity, number> = {
  blocking: 0.5,
  should_fix: 0.5,
  nit: 0.7
};

// Not reviewed: lockfiles, generated code, binaries. Everything else is, including
// workflows, dependency manifests, SQL and the Markdown that steers agents.
export const IGNORE: readonly string[] = [
  "**/Cargo.lock",
  "**/pnpm-lock.yaml",
  "**/package-lock.json",
  "**/yarn.lock",
  "**/bun.lock",
  "**/bun.lockb",
  "crates/workspace-hack/**",
  "json-schemas/**",
  "oxlint-suppressions.json",
  "**/*.min.js",
  "**/*.min.css",
  "**/*.map",
  "**/*.{png,jpg,jpeg,gif,webp,ico,svg,pdf,mp4,mov,webm,woff,woff2,ttf,otf,zip,gz,tgz,parquet,duckdb,db}"
];

// Paths where a person must approve (the `high-risk-approval` status). Short on
// purpose: everything else is reviewed by the pipeline alone. Each area says why in a few
// words, which the status line carries.
export const HIGH_RISK: readonly RiskArea[] = [
  {
    id: "authz",
    reason: "who may see or do what",
    paths: [
      // The model, and since V3-f (contracts-authz folded in) the enforcement
      // port: the `Caller` every enforcement read takes is `crates/kernel/authz/src/port/`.
      "crates/kernel/authz/**",
      "crates/identity/authn/**",
      "crates/access/core/**"
    ]
  },
  {
    id: "migrations",
    reason: "changes prod data a revert won't undo",
    paths: ["crates/infrastructure/migration/**"]
  },
  {
    id: "billing",
    reason: "charges customers' money",
    paths: ["crates/billing/**"]
  },
  {
    id: "ci",
    reason: "runs with secrets, sets merge checks",
    paths: [".github/workflows/**", ".github/actions/**"]
  },
  // The reviewer and gate themselves, the roadmap parser the gate runs included: a PR
  // must not grade its own homework unseen.
  {
    id: "reviewer",
    reason: "a PR would grade its own review",
    paths: ["scripts/review/**", "scripts/roadmap/**"]
  },
  // What the merge train trusts: who owns what (whose approval counts) and which checks
  // must be green. The train reads both from the default branch; changing either is a
  // person's call. (Its scripts are under scripts/review, above.)
  {
    id: "merge-trust",
    reason: "decides who approves and what merges",
    paths: [".github/CODEOWNERS", ".github/merge-train.yml"]
  }
];

// Lens patterns are matched against code, not prose: a doc that mentions `Command::new`,
// or this file, which spells out every pattern, must not trigger a lens.
export const PATCH_EXCLUDE: readonly string[] = ["**/*.md", "**/*.mdx", "scripts/review/**"];

// Surfaces live at `crates/api-<x>/`, `crates/<domain>/api[-<x>]/` after the folder moves, and
// `crates/agentic/<domain>-api/` for the agentic domains (phase D, W3b).
const SERVER = [
  "crates/server/src/**",
  "crates/api-*/**",
  "crates/*/api*/**",
  "crates/agentic/*-api/**"
];

// Focused passes, run when the diff triggers them, highest priority first. `paths`
// match any changed file; `patch` is tested against added lines, only in files
// matching `patchPaths` when given. `prompt` is a file under prompts/.
export const LENSES: readonly Lens[] = [
  {
    id: "authz",
    prompt: "lens-authz.md",
    paths: [
      "crates/kernel/authz/**",
      "crates/identity/authn/**",
      "crates/access/core/**",
      "**/role_guards*"
    ],
    patch:
      /\b(enforce_guard|role_guards|is_owner|is_app_admin|app_admins|OXY_OWNER|existing_allow)\b|Ring::|matches!\([^)]*\b(Owner|Admin)\b/
  },
  {
    id: "security",
    prompt: "lens-security.md",
    paths: ["crates/identity/authn/**", "**/oauth/**", "**/secrets/**"],
    patch:
      /\b(unsafe|Command::new|dangerouslySetInnerHTML|innerHTML|eval\(|from_raw_parts|set_cookie|jwt|hmac|signature|presign|csrf|redirect_uri|api_key|password)\b|format!\(\s*"\s*(SELECT|INSERT|UPDATE|DELETE)/i
  },
  {
    id: "data-placement",
    prompt: "lens-data-placement.md",
    paths: ["crates/infrastructure/migration/**", "crates/kernel/entity/**"],
    patch: /\b(Table::create|create_table|CREATE TABLE|ctx\.oltp|ctx\.airhouse|ctx\.storage)\b/i
  },
  {
    id: "migrations",
    prompt: "lens-migrations.md",
    paths: ["crates/infrastructure/migration/**", "**/migrations/**", "**/*.sql"],
    patch:
      /\b(ALTER TABLE|DROP (TABLE|COLUMN)|RENAME (COLUMN|TO)|CREATE (UNIQUE )?INDEX|drop_column|rename_column)\b/i
  },
  {
    id: "routes",
    prompt: "lens-routes.md",
    paths: [
      "crates/server/src/router/**",
      "crates/infrastructure/app-core/src/pods/**",
      "**/role_manifest*"
    ],
    patch: /\.(route|nest)\(|\bworkspace_path\(|\bresolve_state_dir\(|\bGitClient\b/,
    patchPaths: SERVER
  },
  {
    id: "compile-boundary",
    prompt: "lens-compile-boundary.md",
    paths: ["crates/infrastructure/oxy-compile/**"],
    patch: /ConfigManager::resolve_|\bread_to_string\(|\bworkspace_path\(\)|\.ya?ml"/,
    patchPaths: [
      ...SERVER,
      "crates/agentic/**",
      "crates/infrastructure/airconductor/**",
      "crates/composition/commands/src/workspace_creator.rs"
    ]
  },
  {
    id: "task-spec",
    prompt: "lens-task-spec.md",
    paths: [],
    patch: /\btokio::spawn\b|\bspawn_blocking\b|\binterval\(|\bTaskSpec\b/,
    patchPaths: SERVER
  },
  {
    id: "custom-apps-perf",
    prompt: "lens-custom-apps-perf.md",
    paths: [
      "**/custom_apps_serve.rs",
      "**/projects/query.rs",
      "**/semantic_query.rs",
      "**/custom_apps/**"
    ],
    patch: /customer-apps|Cache-Control/,
    patchPaths: SERVER
  },
  {
    id: "ci",
    prompt: "lens-ci.md",
    paths: [".github/**", "justfile", "scripts/**"]
  },
  {
    id: "agent-guidance",
    prompt: "lens-agent-guidance.md",
    paths: [
      "**/CLAUDE.md",
      "**/AGENTS.md",
      ".claude/**",
      "product-context.md",
      "internal-docs/backend-architecture.md"
    ]
  },
  {
    id: "architecture",
    prompt: "lens-architecture.md",
    paths: ["**/Cargo.toml", "crates/agentic/**", "crates/infrastructure/airconductor/**"]
  }
];

// Read-only tools. `git` is allowed so a reviewer can see why a line exists. Nothing
// that can print the environment (`jq -n env` could): see src/redact.ts.
export const ALLOWED_TOOLS: readonly string[] = [
  "Read",
  "Grep",
  "Glob",
  "Bash(git diff:*)",
  "Bash(git log:*)",
  "Bash(git show:*)",
  "Bash(git blame:*)",
  "Bash(ast-grep:*)",
  "mcp__code-review-graph"
];
