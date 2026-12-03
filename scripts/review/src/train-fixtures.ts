// Fixtures for the merge train's self-tests (train.test.ts, train-tick.test.ts).

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import type {
  CheckRun,
  CheckWorkflow,
  LabelEvent,
  MainDelta,
  PrFacts,
  StatusEntry,
  StatusRun,
  TickInput
} from "./train.ts";
import type { TrainConfig } from "./train-config.ts";
import { parseTrainConfig } from "./train-config.ts";

export const ROOT = join(dirname(fileURLToPath(import.meta.url)), "../../..");
export const CONFIG_TEXT = readFileSync(join(ROOT, ".github/merge-train.yml"), "utf8");
export const cfg: TrainConfig = parseTrainConfig(CONFIG_TEXT);

// --- Fixtures ---------------------------------------------------------------------------

export const HEAD = "a".repeat(40);
export const CI = ".github/workflows/ci.yaml";
/** The CI run a PR's push started on the head. */
export const PR_RUN: CheckWorkflow = {
  path: CI,
  event: "pull_request",
  suiteId: 1,
  createdAt: "2026-12-03T10:01:00Z"
};
/** A check run GitHub Actions made from a ci.yaml run, as the reader annotates it. */
export const run = (name: string, status: string, conclusion: string | null): CheckRun => ({
  name,
  status,
  conclusion,
  app: { slug: "github-actions" },
  workflow: PR_RUN
});
export const ok = (name: string): CheckRun => run(name, "completed", "success");
/** The same check run, from ci.yaml's run on a push to the candidate branch. */
export const candidateRun = (r: CheckRun): CheckRun => ({
  ...r,
  workflow: {
    path: CI,
    event: "push",
    suiteId: 7,
    createdAt: "2026-12-03T10:06:00Z",
    headBranch: cfg.candidateBranch
  }
});
export const skipped = (name: string): CheckRun => run(name, "completed", "skipped");
export const GATE_BOT = { login: "github-actions[bot]" };
/** The run review-gate.yaml's statuses link to: the default branch's copy. */
export const GATE_RUN: StatusRun = {
  path: ".github/workflows/review-gate.yaml",
  event: "workflow_run",
  headBranch: "main"
};
export const gateStatus = (
  context: string,
  state: string,
  run: StatusRun | null = GATE_RUN
): StatusEntry => ({
  context,
  state,
  creator: GATE_BOT,
  run
});
export const greenStatuses: StatusEntry[] = cfg.statuses.map((context) =>
  gateStatus(context, "success")
);

/** The non-Rust jobs every CI run reports, green or skipped by CI. */
const otherJobs = (): CheckRun[] => [
  ok("No dead runner labels"),
  ok("Format web"),
  ok("Build web"),
  ok("Web unit tests (Vitest)"),
  skipped("SDK packages (typecheck, lint, test, build)"),
  skipped("Scaffold templates"),
  ok("Typecheck CI scripts"),
  ok("Lint for bugs (Biome + type-aware Oxlint)"),
  skipped("Canary unit tests and typecheck"),
  skipped("Agentic browser tests")
];

/** Every required check green, as on #4907's head. */
export const greenRuns = (): CheckRun[] => [
  ok("Changesets / changesets"),
  ok("Format cargo, check & test (check)"),
  ok("Format cargo, check & test (test)"),
  ok("Build oxy"),
  ok("Archive Rust tests"),
  ok("Rust tests (1/8)"),
  ok("Rust tests (2/8)"),
  ok("Quick checks (Trivy, rustfmt, crate layering, code metrics, canary zoo)"),
  ...otherJobs()
];

/** A web-only PR: test selection skipped the Rust jobs, as on #4894's head. */
export const webOnlyRuns = (): CheckRun[] => [
  ok("Changesets / changesets"),
  skipped("Format cargo, check & test (check)"),
  skipped("Format cargo, check & test (test)"),
  skipped("Build oxy"),
  skipped("Archive Rust tests"),
  skipped(
    // biome-ignore lint/suspicious/noTemplateCurlyInString: the literal name GitHub gives a skipped matrix job
    "Rust tests (${{ matrix.partition }}/${{ needs.cargo-test-archive.outputs.partition-count }})"
  ),
  ok("Quick checks (Trivy, rustfmt, crate layering, code metrics, canary zoo)"),
  ...otherJobs()
];

export const pr = (o: Partial<PrFacts> = {}): PrFacts => ({
  number: 1,
  draft: false,
  fromFork: false,
  baseRef: "main",
  defaultBranch: "main",
  headSha: HEAD,
  mergeableState: "clean",
  files: [{ filename: "crates/core/src/lib.rs" }],
  filesComplete: true,
  ...o
});

export const upToDate: MainDelta = { behindBy: 0, files: [], complete: true };
export const T0 = new Date("2026-12-03T10:00:00Z");
export const minutesLater = (m: number) => new Date(T0.getTime() + m * 60_000);

export const input = (o: Partial<TickInput> = {}): TickInput => ({
  pr: pr(),
  checkRuns: greenRuns(),
  statuses: greenStatuses,
  delta: upToDate,
  approval: { state: "none", why: "no high-risk path" },
  since: T0,
  now: minutesLater(5),
  ...o
});

export const behind = (files: string[], o: Partial<MainDelta> = {}): MainDelta => ({
  behindBy: 3,
  files: files.map((filename) => ({ filename })),
  complete: true,
  ...o
});

/** #4910's head on 2026-12-03, during the outage: one unrelated skipped run, no status. */
export const outageRuns: CheckRun[] = [skipped("Draft Content Changelog")];

export const labeled = (
  login: string,
  type: string,
  at: string,
  name = "merge-train"
): LabelEvent => ({
  event: "labeled",
  label: { name },
  actor: { login, type },
  created_at: at
});
