// The merge train's settings, from .github/merge-train.yml. The train's job runs Node
// with no install, so this reads a small YAML subset itself and refuses anything
// outside it: a line it cannot place is an error, never a guess.

export interface TrainConfig {
  label: string;
  mergeMethod: "squash" | "merge" | "rebase";
  stallMinutes: number;
  timeoutMinutes: number;
  /** Check-run names or `*` patterns: success, or skipped by CI. */
  checks: string[];
  /** Check-run names or patterns: success only. */
  mustSucceed: string[];
  /** Commit-status contexts: success only. */
  statuses: string[];
  /** Advisory check runs, never required. */
  ignored: string[];
  /** Path globs CI ignores: a PR made only of these gets no CI run. */
  ciPathsIgnore: string[];
  /** Path globs that overlap every crate. */
  alwaysRefresh: string[];
  /** `crates/<x>` directories whose children are units of their own. */
  unitParents: string[];
  /** The app whose check runs count (GitHub Actions' slug). */
  checkApp: string;
  /** Workflow files whose check runs count. */
  checkWorkflows: string[];
  /** Logins whose commit statuses count. */
  statusCreators: string[];
  /** Workflow files whose runs a counted status's `target_url` must name. */
  statusWorkflows: string[];
  /** The branch the train builds merge results on; ci.yaml runs on a push to it. */
  candidateBranch: string;
  /** The most PRs one candidate holds. */
  batchMax: number;
  /**
   * Workflow files a PR may change and still ride the candidate: ones a push to the
   * candidate branch never runs. Any other workflow change keeps the PR on update-branch.
   */
  candidateWorkflows: string[];
}

type Raw = Map<string, string | string[]>;

function scalar(text: string, line: number): string {
  const t = text.trim();
  if (t.startsWith('"')) {
    try {
      const v: unknown = JSON.parse(t);
      if (typeof v === "string") return v;
    } catch {
      // fall through to the error below
    }
    throw new Error(`merge-train.yml:${line}: bad double-quoted string ${t}`);
  }
  if (t.startsWith("'")) {
    if (t.length < 2 || !t.endsWith("'"))
      throw new Error(`merge-train.yml:${line}: bad string ${t}`);
    return t.slice(1, -1).replaceAll("''", "'");
  }
  if (/^[[{&*!|>%@`]/.test(t) || t === "")
    throw new Error(`merge-train.yml:${line}: unsupported value ${JSON.stringify(t)}`);
  return t;
}

/** The line without a trailing comment. A `#` inside quotes is text. */
function stripComment(line: string): string {
  let quote: string | null = null;
  for (let i = 0; i < line.length; i++) {
    const c = line[i];
    if (quote) {
      if (c === quote) quote = null;
    } else if (c === '"' || c === "'") quote = c;
    else if (c === "#" && (i === 0 || /\s/.test(line[i - 1] ?? ""))) return line.slice(0, i);
  }
  return line;
}

/** Parse the subset: `key: value`, or `key:` then `  - item` lines. */
export function parseSubset(text: string): Raw {
  const out: Raw = new Map();
  let list: string[] | null = null;
  text.split("\n").forEach((rawLine, i) => {
    const n = i + 1;
    const line = stripComment(rawLine).trimEnd();
    if (line.trim() === "") return;
    const item = /^\s+- (.*)$/.exec(line);
    if (item) {
      if (!list) throw new Error(`merge-train.yml:${n}: list item outside a list`);
      list.push(scalar(item[1] ?? "", n));
      return;
    }
    const kv = /^([a-z_]+):(?:\s+(.*))?$/.exec(line);
    if (!kv?.[1]) throw new Error(`merge-train.yml:${n}: cannot read ${JSON.stringify(line)}`);
    if (out.has(kv[1])) throw new Error(`merge-train.yml:${n}: ${kv[1]} given twice`);
    if (kv[2] === undefined || kv[2].trim() === "") {
      list = [];
      out.set(kv[1], list);
    } else {
      list = null;
      out.set(kv[1], scalar(kv[2], n));
    }
  });
  return out;
}

function str(raw: Raw, key: string): string {
  const v = raw.get(key);
  if (typeof v !== "string") throw new Error(`merge-train.yml: ${key} must be a string`);
  return v;
}

function int(raw: Raw, key: string): number {
  const v = Number(str(raw, key));
  if (!Number.isInteger(v) || v <= 0)
    throw new Error(`merge-train.yml: ${key} must be a positive integer`);
  return v;
}

function strings(raw: Raw, key: string): string[] {
  const v = raw.get(key);
  if (!Array.isArray(v)) throw new Error(`merge-train.yml: ${key} must be a list`);
  return v;
}

const KEYS = [
  "label",
  "merge_method",
  "stall_minutes",
  "timeout_minutes",
  "checks",
  "must_succeed",
  "statuses",
  "ignored",
  "ci_paths_ignore",
  "always_refresh",
  "unit_parents",
  "check_app",
  "check_workflows",
  "status_creators",
  "status_workflows",
  "candidate_branch",
  "batch_max",
  "candidate_workflows"
];

/** The candidate branch is force-moved by the train, so it may never be main or a release. */
function candidateBranch(name: string): string {
  if (!/^merge-train\/[a-z0-9-]+$/.test(name))
    throw new Error(`merge-train.yml: candidate_branch ${name} must be merge-train/<name>`);
  return name;
}

/** Exact workflow file paths, never a glob: each one is a decision about one file. */
function workflowFiles(paths: string[]): string[] {
  for (const p of paths)
    if (!/^\.github\/workflows\/[a-z0-9-]+\.ya?ml$/.test(p))
      throw new Error(`merge-train.yml: candidate_workflows entry ${p} is not one workflow file`);
  return paths;
}

export function parseTrainConfig(text: string): TrainConfig {
  const raw = parseSubset(text);
  for (const k of raw.keys())
    if (!KEYS.includes(k)) throw new Error(`merge-train.yml: unknown key ${k}`);
  const mergeMethod = str(raw, "merge_method");
  if (mergeMethod !== "squash" && mergeMethod !== "merge" && mergeMethod !== "rebase")
    throw new Error(`merge-train.yml: merge_method ${mergeMethod} is not squash, merge or rebase`);
  return {
    label: str(raw, "label"),
    mergeMethod,
    stallMinutes: int(raw, "stall_minutes"),
    timeoutMinutes: int(raw, "timeout_minutes"),
    checks: strings(raw, "checks"),
    mustSucceed: strings(raw, "must_succeed"),
    statuses: strings(raw, "statuses"),
    ignored: strings(raw, "ignored"),
    ciPathsIgnore: strings(raw, "ci_paths_ignore"),
    alwaysRefresh: strings(raw, "always_refresh"),
    unitParents: strings(raw, "unit_parents"),
    checkApp: str(raw, "check_app"),
    checkWorkflows: strings(raw, "check_workflows"),
    statusCreators: strings(raw, "status_creators"),
    statusWorkflows: strings(raw, "status_workflows"),
    candidateBranch: candidateBranch(str(raw, "candidate_branch")),
    batchMax: int(raw, "batch_max"),
    candidateWorkflows: workflowFiles(strings(raw, "candidate_workflows"))
  };
}

/** A check-name pattern: `*` is any run of characters, everything else literal. */
export function nameMatcher(pattern: string): RegExp {
  const body = pattern
    .split("*")
    .map((part) => part.replace(/[.+?^${}()|[\]\\]/g, "\\$&"))
    .join(".*");
  return new RegExp(`^${body}$`);
}

/** A path glob: `**` crosses `/`, `*` does not. */
export function pathMatcher(glob: string): RegExp {
  let body = "";
  for (let i = 0; i < glob.length; i++) {
    const c = glob[i] ?? "";
    if (c === "*" && glob[i + 1] === "*") {
      body += ".*";
      i++;
    } else if (c === "*") body += "[^/]*";
    else body += c.replace(/[.+?^${}()|[\]\\]/g, "\\$&");
  }
  return new RegExp(`^${body}$`);
}
