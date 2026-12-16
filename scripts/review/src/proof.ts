// Proof runs, the pure half: what a `prove` request may ask for, the command it becomes, and the
// verdict on what came back. internal-docs/2026-12-15-review-proof-runs-design.md.
//
// Nothing here touches a process, a file or the clock, so every rule is a table in
// proof.test.ts. The verdict is decided here, in code, from the exit code and a text match,
// never by the model reading the output (design, "The verdict on the run"). A proof only ever
// promotes a finding: no outcome below means "the finding is wrong".

export type ProofMode = "off" | "observe" | "promote";
export type ProofOutcome = "reproduced" | "inconclusive" | "not_reproduced" | "skipped";
export type ProofCheck =
  | { kind: "rust_unit"; crate: string; filter: string }
  | { kind: "vitest"; package: string; file: string };

export interface ProofRequest {
  cid: string; // the candidate id the verifier sees (C1, C2, ...)
  test: { path: string; content: string; apply: "append" | "create" };
  check: ProofCheck;
  predicted: string; // the assertion/panic text it expects in the output
}

export interface RunOutput {
  exit: number | null;
  timedOut: boolean;
  tail: string; // last 200 lines
}

export interface ProofRecord {
  outcome: ProofOutcome;
  reason: string; // one line, why this outcome
  check: ProofCheck;
  command: string; // the argv joined for display
  test: { path: string; content: string };
  digest: string; // sha256 hex of the head run's full captured output
  pod: string; // sandbox pod name, "" when none was claimed
  ms: number;
  base?: "failed" | "passed" | "absent"; // the merge-base run, when one happened
}

/** Unknown value = off: a typo in a repository variable must not turn a paid step on. */
export function parseProofMode(v: string | undefined): ProofMode {
  const mode = (v ?? "").trim().toLowerCase();
  return mode === "observe" || mode === "promote" ? mode : "off";
}

/**
 * Shorter than this and a predicted failure matches almost any output ("error", "FAILED"),
 * so a compile error or an unrelated failure would read as a reproduction.
 */
export const MIN_PREDICTED = 12;
const MAX_PREDICTED = 500;
export const MAX_CONTENT_BYTES = 20 * 1024;
const MAX_FILTER = 200;
const MAX_PATH = 300;
const TAIL_LINES = 200;

// One path segment: no dot-leading names, which rules out "." and "..", and nothing a shell,
// a glob or a tar member name would treat specially.
const SEGMENT = /^[A-Za-z0-9_@+-][A-Za-z0-9_.@+-]*$/;
const CID = /^C\d+$/;
const CRATE = /^[a-z0-9_-]+$/;
const RUST_PATH = /^crates\/(?:[^/]+\/)*src\/(?:[^/]+\/)*[^/]+\.rs$/;
const VITEST_PATH = /\.test\.tsx?$/;

type Files = { exists(path: string): boolean };
type Rejected = { error: string };

/** A relative, `..`-free path inside the checkout, or null. */
export function cleanPath(p: unknown): string | null {
  if (typeof p !== "string" || p.length === 0 || p.length > MAX_PATH) return null;
  return p.split("/").every((s) => SEGMENT.test(s)) ? p : null;
}

const isObject = (v: unknown): v is Record<string, unknown> =>
  typeof v === "object" && v !== null && !Array.isArray(v);

function checkRust(c: Record<string, unknown>): ProofCheck | Rejected {
  const { crate, filter } = c;
  if (typeof crate !== "string" || !CRATE.test(crate) || crate.length > 100)
    return { error: "check.crate must match ^[a-z0-9_-]+$" };
  if (typeof filter !== "string" || !filter.trim() || filter.length > MAX_FILTER)
    return { error: `check.filter must be 1 to ${MAX_FILTER} characters` };
  if (/[\n\r\0]/.test(filter)) return { error: "check.filter must not contain newlines or NUL" };
  return { kind: "rust_unit", crate, filter };
}

function checkVitest(c: Record<string, unknown>): ProofCheck | Rejected {
  const pkg = cleanPath(c.package);
  const file = cleanPath(c.file);
  if (!pkg) return { error: "check.package must be a relative directory without `..`" };
  if (!file) return { error: "check.file must be a relative path without `..`" };
  return { kind: "vitest", package: pkg, file };
}

function parseCheck(raw: unknown): ProofCheck | Rejected {
  if (!isObject(raw)) return { error: "check is required" };
  if (raw.kind === "rust_unit") return checkRust(raw);
  if (raw.kind === "vitest") return checkVitest(raw);
  return { error: "check.kind must be rust_unit or vitest" };
}

function parseTest(raw: unknown): ProofRequest["test"] | Rejected {
  if (!isObject(raw)) return { error: "test is required" };
  const { path, content, apply } = raw;
  const clean = cleanPath(path);
  if (!clean) return { error: "test.path must be a relative path without `..`" };
  if (apply !== "append" && apply !== "create")
    return { error: "test.apply must be append or create" };
  if (typeof content !== "string" || !content.trim()) return { error: "test.content is empty" };
  if (content.includes("\0")) return { error: "test.content must not contain NUL" };
  if (Buffer.byteLength(content) > MAX_CONTENT_BYTES)
    return { error: `test.content is over ${MAX_CONTENT_BYTES / 1024} KB` };
  return { path: clean, content, apply };
}

function rustRules(test: ProofRequest["test"], files: Files): string | null {
  if (!RUST_PATH.test(test.path)) return "a rust_unit test goes in crates/**/src/**.rs";
  if (test.apply !== "append") return "a rust_unit test is appended (apply: append)";
  if (!files.exists(test.path)) return `${test.path} does not exist at the head`;
  return null;
}

function vitestRules(
  test: ProofRequest["test"],
  check: Extract<ProofCheck, { kind: "vitest" }>,
  files: Files
): string | null {
  if (!VITEST_PATH.test(test.path)) return "a vitest test file ends .test.ts or .test.tsx";
  if (test.apply !== "create") return "a vitest test is a new file (apply: create)";
  if (check.file !== test.path) return "check.file must equal test.path";
  if (files.exists(test.path)) return `${test.path} already exists: a proof adds a new file`;
  const dir = test.path.slice(0, test.path.lastIndexOf("/"));
  if (!dir || !files.exists(dir)) return "the test file's directory does not exist at the head";
  if (!test.path.startsWith(`${check.package}/`))
    return "check.package must be a directory above the test file";
  if (!files.exists(`${check.package}/package.json`)) return `${check.package} has no package.json`;
  return null;
}

/**
 * Everything a request must satisfy before a pod is claimed. A rejected request costs
 * nothing: the tool answers `skipped` with the reason, so the model can correct it.
 */
export function validateRequest(req: unknown, files: Files): ProofRequest | Rejected {
  if (!isObject(req)) return { error: "the request must be an object" };
  if (typeof req.cid !== "string" || !CID.test(req.cid)) return { error: "cid must be C<number>" };
  const test = parseTest(req.test);
  if ("error" in test) return test;
  const check = parseCheck(req.check);
  if ("error" in check) return check;
  const predicted = req.predicted;
  if (typeof predicted !== "string" || predicted.trim().length < MIN_PREDICTED)
    return {
      error: `predicted must be the exact assertion or panic text, at least ${MIN_PREDICTED} characters`
    };
  if (predicted.length > MAX_PREDICTED || predicted.includes("\0"))
    return { error: `predicted must be under ${MAX_PREDICTED} characters` };
  const broken =
    check.kind === "rust_unit" ? rustRules(test, files) : vitestRules(test, check, files);
  return broken ? { error: broken } : { cid: req.cid, test, check, predicted };
}

/** The argv run in the pod: no shell, so no string of the model's is ever parsed as one. */
export function commandFor(check: ProofCheck): string[] {
  if (check.kind === "rust_unit")
    return ["cargo", "nextest", "run", "-p", check.crate, "--lib", "-E", check.filter];
  return ["pnpm", "exec", "vitest", "run", check.file.slice(check.package.length + 1)];
}

/** Where `commandFor` runs, relative to the checkout root: the package dir for vitest. */
export function cwdFor(check: ProofCheck): string {
  return check.kind === "vitest" ? check.package : ".";
}

/** An argv as one line a person can read and paste; quoting is for display only. */
export function displayCommand(argv: readonly string[]): string {
  return argv
    .map((a) => (/^[A-Za-z0-9_@%+=:,./-]+$/.test(a) ? a : `'${a.replace(/'/g, "'\\''")}'`))
    .join(" ");
}

// biome-ignore lint/suspicious/noControlCharactersInRegex: matching the ESC byte is the point
const ANSI = /\u001b\[[0-9;?]*[A-Za-z]/g;
export const stripAnsi = (s: string): string => s.replace(ANSI, "");

/** The last `TAIL_LINES` lines, colour codes gone and one runaway line cut. */
export function tailOf(output: string): string {
  const lines = stripAnsi(output).split("\n");
  if (lines.length && lines[lines.length - 1] === "") lines.pop();
  return lines
    .slice(-TAIL_LINES)
    .map((l) => (l.length > 1000 ? `${l.slice(0, 1000)}...` : l))
    .join("\n");
}

function compileFailed(check: ProofCheck, tail: string): boolean {
  if (check.kind === "rust_unit") return /error\[E\d+\]|could not compile/.test(tail);
  // Vitest prints a "Tests" summary line only when a test ran; an import or syntax error
  // fails the file before any does.
  return (
    /Transform failed|SyntaxError|No test files found/.test(tail) || !/^\s*Tests\s/m.test(tail)
  );
}

type Verdict = { outcome: ProofOutcome; reason: string };

// What a source-frame line looks like once a runner has put a gutter in front of it:
// vitest's `  4|   expect(x).toBe(1)` and `> 12 | ...`.
const GUTTER = /^\s*(?:[>\u276f]\s*)?\d+\s*\|/;

/**
 * The output without the lines that only echo the test's own source. A runner prints source
 * frames around a failure (vitest does, with a gutter), so a test that fails for another
 * reason can still contain the predicted text, if the test's source does. A line counts as
 * an echo when its trimmed text, gutter removed, is a trimmed line of the test content. The
 * assertion message the test is meant to produce is not an echo unless it sits on a source
 * line of its own as written; a panic line or a `left/right` line is never one.
 */
function withoutSourceLines(tail: string, testContent: string | undefined): string {
  if (!testContent) return tail;
  const source = new Set(
    testContent
      .split("\n")
      .map((l) => l.trim())
      .filter(Boolean)
  );
  return tail
    .split("\n")
    .filter((line) => {
      const bare = line.replace(GUTTER, "").trim();
      return !bare || !(source.has(line.trim()) || source.has(bare));
    })
    .join("\n");
}

function failedAtBase(
  base: RunOutput | "absent" | undefined,
  predicted: string,
  testContent: string | undefined
): boolean {
  if (!base || base === "absent") return false;
  return (
    base.exit !== 0 && withoutSourceLines(stripAnsi(base.tail), testContent).includes(predicted)
  );
}

/**
 * The verdict on one run. `reproduced` needs the check to fail AND its output to contain the
 * predicted text (on a line that is not an echo of `testContent`, when that is given), and the
 * same test not to fail the same way at the merge base (that is a pre-existing bug, which the
 * review keeps out of scope). Anything else says why it did not.
 */
export function judge(
  head: RunOutput,
  predicted: string,
  check: ProofCheck,
  base?: RunOutput | "absent",
  testContent?: string
): Verdict {
  if (head.timedOut) return { outcome: "inconclusive", reason: "the check timed out" };
  if (head.exit === 0) return { outcome: "not_reproduced", reason: "the test passed" };
  if (head.exit === null)
    return { outcome: "inconclusive", reason: "the check did not exit normally" };
  const tail = stripAnsi(head.tail);
  if (compileFailed(check, tail))
    return { outcome: "inconclusive", reason: "the test did not compile or did not run" };
  const want = predicted.trim();
  if (want.length < MIN_PREDICTED)
    return {
      outcome: "inconclusive",
      reason: `the predicted text is under ${MIN_PREDICTED} characters, too short to tell failures apart`
    };
  if (!withoutSourceLines(tail, testContent).includes(want))
    return { outcome: "inconclusive", reason: "the test failed differently than predicted" };
  if (failedAtBase(base, want, testContent))
    return {
      outcome: "inconclusive",
      reason: "the test fails at the merge base too: a pre-existing bug"
    };
  return { outcome: "reproduced", reason: "the test failed with the predicted text" };
}
