import assert from "node:assert/strict";
import { test } from "node:test";
import type { ProofCheck, ProofRequest, RunOutput } from "./proof.ts";
import {
  commandFor,
  displayCommand,
  judge,
  parseProofMode,
  tailOf,
  validateRequest
} from "./proof.ts";

const RUST: ProofCheck = { kind: "rust_unit", crate: "oxy-authz", filter: "test(denies_member)" };
const VITEST: ProofCheck = { kind: "vitest", package: "web-app", file: "web-app/src/a/b.test.ts" };
const PREDICTED = "assertion `left == right` failed";

const out = (o: Partial<RunOutput>): RunOutput => ({ exit: 101, timedOut: false, tail: "", ...o });
const rustFail = out({ tail: `thread 'x' panicked\n${PREDICTED}\n  left: 1\n right: 2` });

// A tree with exactly these paths (files and directories).
const tree = (...paths: string[]) => ({ exists: (p: string) => paths.includes(p) });
const HEAD_FILES = tree(
  "crates/kernel/authz/src/lib.rs",
  "web-app",
  "web-app/package.json",
  "web-app/src/a"
);

const rustReq = (o: Record<string, unknown> = {}) => ({
  cid: "C1",
  test: {
    path: "crates/kernel/authz/src/lib.rs",
    content: "#[cfg(test)] mod p {}",
    apply: "append"
  },
  check: RUST,
  predicted: PREDICTED,
  ...o
});
const vitestReq = (o: Record<string, unknown> = {}) => ({
  cid: "C2",
  test: { path: "web-app/src/a/b.test.ts", content: "it('x', () => {})", apply: "create" },
  check: VITEST,
  predicted: PREDICTED,
  ...o
});
const error = (r: unknown): string => {
  assert.ok(
    r && typeof r === "object" && "error" in r,
    `expected a rejection, got ${JSON.stringify(r)}`
  );
  return String((r as { error: string }).error);
};

test("REVIEW_PROOF: unknown or unset is off", () => {
  assert.equal(parseProofMode(undefined), "off");
  assert.equal(parseProofMode(""), "off");
  assert.equal(parseProofMode("true"), "off");
  assert.equal(parseProofMode("observe"), "observe");
  assert.equal(parseProofMode(" Promote "), "promote");
});

test("validateRequest accepts the two shapes it exists for", () => {
  const r = validateRequest(rustReq(), HEAD_FILES) as ProofRequest;
  assert.equal(r.cid, "C1");
  assert.equal(r.check.kind, "rust_unit");
  const v = validateRequest(vitestReq(), HEAD_FILES) as ProofRequest;
  assert.equal(v.test.apply, "create");
});

test("a predicted failure that is empty or short cannot count: it must be 12+ characters", () => {
  for (const predicted of ["", "   ", "error", "FAILED", "assert fail"])
    assert.match(
      error(validateRequest(rustReq({ predicted }), HEAD_FILES)),
      /predicted/,
      predicted
    );
});

test("a test path that escapes the checkout, or names the wrong file, is rejected", () => {
  const bad = [
    "../crates/kernel/authz/src/lib.rs",
    "crates/kernel/authz/src/../src/lib.rs",
    "/crates/kernel/authz/src/lib.rs",
    "crates//kernel/authz/src/lib.rs",
    "crates/kernel/authz/src/./lib.rs",
    "crates/kernel/authz/src/lib.rs\0",
    "crates\\kernel\\authz\\src\\lib.rs",
    "crates/kernel/authz/tests/lib.rs", // not under src/
    "crates/kernel/authz/src/lib.ts", // not .rs
    "crates/kernel/authz/src/gone.rs" // not at head
  ];
  for (const path of bad) {
    const files = path.endsWith("gone.rs")
      ? HEAD_FILES
      : tree(path, "crates/kernel/authz/src/lib.rs");
    const r = validateRequest(rustReq({ test: { path, content: "x", apply: "append" } }), files);
    assert.ok("error" in r, `accepted ${JSON.stringify(path)}`);
  }
  for (const path of [
    "../web-app/src/a/b.test.ts",
    "/web-app/src/a/b.test.ts",
    "web-app/src/a/b.ts", // not a test file
    "web-app/src/a/b.test.ts/.." // nonsense
  ]) {
    const r = validateRequest(
      vitestReq({
        test: { path, content: "x", apply: "create" },
        check: { ...VITEST, file: path }
      }),
      HEAD_FILES
    );
    assert.ok("error" in r, `accepted ${JSON.stringify(path)}`);
  }
});

test("rust_unit rules: append only, crate and filter shapes", () => {
  const create = rustReq({
    test: { path: "crates/kernel/authz/src/lib.rs", content: "x", apply: "create" }
  });
  assert.match(error(validateRequest(create, HEAD_FILES)), /append/);
  const crate = (c: string) => rustReq({ check: { ...RUST, crate: c } });
  for (const c of ["", "Oxy_Authz", "a b", "a;b", "a/b"])
    assert.match(error(validateRequest(crate(c), HEAD_FILES)), /crate/, c);
  const filter = (f: string) => rustReq({ check: { ...RUST, filter: f } });
  for (const f of ["", "a\nb", "a\0b", "x".repeat(201)])
    assert.match(error(validateRequest(filter(f), HEAD_FILES)), /filter/);
  assert.ok(!("error" in validateRequest(filter("x".repeat(200)), HEAD_FILES)));
});

test("vitest rules: a new file, an existing directory, a package.json above it", () => {
  const exists = tree(
    "web-app",
    "web-app/package.json",
    "web-app/src/a",
    "web-app/src/a/b.test.ts"
  );
  assert.match(error(validateRequest(vitestReq(), exists)), /already exists/);
  assert.match(
    error(validateRequest(vitestReq(), tree("web-app", "web-app/package.json"))),
    /directory/
  );
  assert.match(error(validateRequest(vitestReq(), tree("web-app/src/a"))), /package\.json/);
  const other = vitestReq({ check: { ...VITEST, file: "web-app/src/a/c.test.ts" } });
  assert.match(error(validateRequest(other, HEAD_FILES)), /check\.file/);
  const outside = vitestReq({ check: { ...VITEST, package: "sdk/cli" } });
  assert.match(
    error(validateRequest(outside, tree("sdk/cli", "sdk/cli/package.json", "web-app/src/a"))),
    /package/
  );
  const append = vitestReq({
    test: { path: "web-app/src/a/b.test.ts", content: "x", apply: "append" }
  });
  assert.match(error(validateRequest(append, HEAD_FILES)), /apply/);
});

test("cid, content size and shape", () => {
  for (const cid of ["", "c1", "C", "C1;", "F1", 1])
    assert.match(error(validateRequest(rustReq({ cid }), HEAD_FILES)), /cid/);
  const big = rustReq({
    test: {
      path: "crates/kernel/authz/src/lib.rs",
      content: "x".repeat(20 * 1024 + 1),
      apply: "append"
    }
  });
  assert.match(error(validateRequest(big, HEAD_FILES)), /KB/);
  const exact = rustReq({
    test: {
      path: "crates/kernel/authz/src/lib.rs",
      content: "x".repeat(20 * 1024),
      apply: "append"
    }
  });
  assert.ok(!("error" in validateRequest(exact, HEAD_FILES)));
  for (const junk of [null, 3, "x", [], {}])
    assert.ok("error" in validateRequest(junk, HEAD_FILES));
});

test("commandFor is an argv, with the vitest file relative to its package", () => {
  assert.deepEqual(commandFor(RUST), [
    "cargo",
    "nextest",
    "run",
    "-p",
    "oxy-authz",
    "--lib",
    "-E",
    "test(denies_member)"
  ]);
  assert.deepEqual(commandFor(VITEST), ["pnpm", "exec", "vitest", "run", "src/a/b.test.ts"]);
  assert.equal(
    displayCommand(commandFor(RUST)),
    "cargo nextest run -p oxy-authz --lib -E 'test(denies_member)'"
  );
});

test("judge: reproduced only when the check fails with the predicted text", () => {
  assert.equal(judge(rustFail, PREDICTED, RUST).outcome, "reproduced");
  assert.equal(
    judge(rustFail, `  ${PREDICTED}  `, RUST).outcome,
    "reproduced",
    "predicted is trimmed"
  );
});

test("judge: a passing test is not_reproduced, a timeout is inconclusive", () => {
  assert.equal(judge(out({ exit: 0, tail: PREDICTED }), PREDICTED, RUST).outcome, "not_reproduced");
  assert.equal(
    judge(out({ exit: null, timedOut: true, tail: PREDICTED }), PREDICTED, RUST).outcome,
    "inconclusive"
  );
  assert.equal(
    judge(out({ exit: null, tail: PREDICTED }), PREDICTED, RUST).outcome,
    "inconclusive"
  );
});

test("judge: a compile failure is inconclusive even when the predicted text is in the output", () => {
  const rust = out({
    tail: `error[E0425]: cannot find value\n${PREDICTED}\nerror: could not compile`
  });
  assert.equal(judge(rust, PREDICTED, RUST).outcome, "inconclusive");
  const noTest = out({ tail: `Test Files  1 failed (1)\n${PREDICTED}` });
  assert.equal(
    judge(noTest, PREDICTED, VITEST).outcome,
    "inconclusive",
    "no Tests line means no test ran"
  );
  const syntax = out({ tail: `SyntaxError: Unexpected token\n Tests  1 failed\n${PREDICTED}` });
  assert.equal(judge(syntax, PREDICTED, VITEST).outcome, "inconclusive");
  const ran = out({ tail: ` FAIL  b.test.ts > x\n${PREDICTED}\n Tests  1 failed (1)` });
  assert.equal(judge(ran, PREDICTED, VITEST).outcome, "reproduced");
});

test("judge: a different failure is inconclusive", () => {
  const r = judge(
    out({ tail: "thread 'x' panicked at src/lib.rs:9: index out of bounds" }),
    PREDICTED,
    RUST
  );
  assert.equal(r.outcome, "inconclusive");
  assert.match(r.reason, /differently/);
});

test("judge: a predicted text under 12 characters never reproduces anything", () => {
  const tail = "thread 'x' panicked: error: FAILED";
  for (const p of ["", " ", "error", "FAILED", "panicked   "]) {
    assert.equal(judge(out({ tail }), p, RUST).outcome, "inconclusive", JSON.stringify(p));
  }
});

test("judge: a test that also fails at the merge base is a pre-existing bug", () => {
  const r = judge(rustFail, PREDICTED, RUST, rustFail);
  assert.equal(r.outcome, "inconclusive");
  assert.match(r.reason, /merge base/);
});

test("judge: a base that passes, is absent, or fails differently still reproduces", () => {
  assert.equal(
    judge(rustFail, PREDICTED, RUST, out({ exit: 0, tail: "ok" })).outcome,
    "reproduced"
  );
  assert.equal(judge(rustFail, PREDICTED, RUST, "absent").outcome, "reproduced");
  assert.equal(
    judge(rustFail, PREDICTED, RUST, out({ tail: "some other panic" })).outcome,
    "reproduced"
  );
});

test("judge ignores colour codes in the output", () => {
  const coloured = out({ tail: `\u001b[31m${PREDICTED}\u001b[0m` });
  assert.equal(judge(coloured, PREDICTED, RUST).outcome, "reproduced");
});

// A vitest failure for the wrong reason: its source frame echoes the test's own text.
const TEST_SRC = [
  "import { it, expect } from 'vitest';",
  "it('denies a member', () => {",
  `  expect(decide('member')).toBe('${PREDICTED}');`,
  PREDICTED,
  "});"
].join("\n");

test("judge: a line that only echoes the test's source does not count as the predicted text", () => {
  // The test source has the predicted text on a line of its own (a constant, a comment).
  const echoed = out({
    tail: [
      " FAIL  b.test.ts > denies a member",
      "ReferenceError: decide is not defined",
      " \u276f b.test.ts:3:3",
      `      4|   ${PREDICTED}`,
      `${PREDICTED}`,
      " Tests  1 failed (1)"
    ].join("\n")
  });
  assert.equal(
    judge(echoed, PREDICTED, VITEST).outcome,
    "reproduced",
    "without the test content it cannot tell"
  );
  const r = judge(echoed, PREDICTED, VITEST, undefined, TEST_SRC);
  assert.equal(r.outcome, "inconclusive");
  assert.match(r.reason, /differently/);
});

test("judge: the assertion message on a line that is not a source line still reproduces", () => {
  const src = `#[test] fn denies() { assert_eq!(a, b, "${PREDICTED}"); }`;
  const failed = out({
    tail: `thread 'denies' panicked at src/lib.rs:9\n${PREDICTED}\n  left: 1\n right: 2\n  source: ${src}`
  });
  assert.equal(judge(failed, PREDICTED, RUST, undefined, src).outcome, "reproduced");
  // Same for vitest: the message is on its own line, the echoed frame line merely contains it.
  const v = out({
    tail: [
      " FAIL  b.test.ts > denies",
      `AssertionError: ${PREDICTED}`,
      "      3|   expect(decide('member')).toBe(true, 'x');",
      " Tests  1 failed (1)"
    ].join("\n")
  });
  assert.equal(
    judge(v, PREDICTED, VITEST, undefined, "expect(decide('member')).toBe(true, 'x');").outcome,
    "reproduced"
  );
});

test("judge: a base run that only echoes the test's source is not a pre-existing failure", () => {
  const base = out({ tail: `error: unrelated\n   3| ${PREDICTED}\n Tests  1 failed (1)` });
  const head = out({ tail: `AssertionError: ${PREDICTED}\n Tests  1 failed (1)` });
  assert.equal(
    judge(head, PREDICTED, VITEST, base).outcome,
    "inconclusive",
    "no content: the echo reads as a base failure"
  );
  assert.equal(judge(head, PREDICTED, VITEST, base, `${PREDICTED}\n`).outcome, "reproduced");
});

test("tailOf keeps the last 200 lines and cuts runaway lines", () => {
  const lines = Array.from({ length: 300 }, (_, i) => `line ${i}`).join("\n");
  const t = tailOf(`${lines}\n`).split("\n");
  assert.equal(t.length, 200);
  assert.equal(t[0], "line 100");
  assert.ok(tailOf("x".repeat(5000)).length < 1100);
});
