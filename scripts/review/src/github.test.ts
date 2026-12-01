import assert from "node:assert/strict";
import { test } from "node:test";
import type { RunResult } from "./exec.ts";
import type { CallPolicy, Transport } from "./github.ts";
import { ATTEMPTS, GhApiError, ghCall, httpStatus, interpret } from "./github.ts";

/** A transport that answers from a script, recording each call and each sleep. */
function scripted(...results: RunResult[]) {
  const calls: (string | undefined)[] = [];
  const sleeps: number[] = [];
  const transport: Transport = {
    run: async (_cmd, _args, opts) => {
      calls.push(opts.input);
      const r = results.shift();
      if (!r) throw new Error("no scripted result left");
      return r;
    },
    sleep: async (ms) => {
      sleeps.push(ms);
    }
  };
  return { transport, calls, sleeps };
}

const ok = (stdout: string): RunResult => ({ code: 0, stdout, stderr: "" });
const fail = (stderr: string): RunResult => ({ code: 1, stdout: "", stderr });
// What gh printed on PR #4780's gate: GitHub answered with an empty body.
const EMPTY_BODY = fail("unexpected end of JSON input");

const STATUS_POST: CallPolicy = { retry: true, emptyOk: true };
const READ: CallPolicy = { retry: true, emptyOk: false };
const COMMENT_POST: CallPolicy = { retry: false, emptyOk: true };
const args = ["api", "repos/o/r/statuses/abc", "--method", "POST", "--input", "-"];

test("httpStatus reads gh's (HTTP nnn) suffix, null without one", () => {
  assert.equal(httpStatus("gh: No commit found for SHA: 00 (HTTP 422)\n"), 422);
  assert.equal(httpStatus("unexpected end of JSON input"), null);
});

test("interpret: an empty 2xx body is success for a write, a lost response for a read", () => {
  assert.deepEqual(interpret(ok(""), true), { ok: true, data: null });
  const read = interpret(ok("  \n"), false);
  assert.equal(read.ok, false);
  assert.equal(!read.ok && read.error.transient, true);
});

test("interpret: a cut-off body is transient, a 4xx is not, a 5xx and 429 are", () => {
  const cut = interpret(ok('{"state":'), true);
  assert.equal(!cut.ok && cut.error.transient, true);
  const bad = interpret(fail("gh: Not Found (HTTP 404)"), true);
  assert.equal(!bad.ok && bad.error.status, 404);
  assert.equal(!bad.ok && bad.error.transient, false);
  for (const code of [500, 502, 429]) {
    const r = interpret(fail(`gh: boom (HTTP ${code})`), true);
    assert.equal(!r.ok && r.error.transient, true, String(code));
  }
});

test("a status post whose response came back empty is retried, and succeeds", async () => {
  const { transport, calls, sleeps } = scripted(EMPTY_BODY, ok('{"state":"pending"}'));
  const data = await ghCall(args, '{"state":"pending"}', STATUS_POST, transport);
  assert.deepEqual(data, { state: "pending" });
  assert.equal(calls.length, 2);
  // The same body both times, after one bounded wait.
  assert.deepEqual(calls, ['{"state":"pending"}', '{"state":"pending"}']);
  assert.equal(sleeps.length, 1);
});

test("a status post that succeeds with an empty body is done in one attempt", async () => {
  const { transport, calls } = scripted(ok(""));
  assert.equal(await ghCall(args, "{}", STATUS_POST, transport), null);
  assert.equal(calls.length, 1);
});

test("a 4xx is thrown at once, never retried", async () => {
  for (const stderr of [
    "gh: Resource not accessible by integration (HTTP 403)",
    "gh: No commit found for SHA: 00 (HTTP 422)"
  ]) {
    const { transport, calls } = scripted(fail(stderr), ok("{}"));
    await assert.rejects(ghCall(args, "{}", STATUS_POST, transport), (e: unknown) => {
      assert.ok(e instanceof GhApiError);
      assert.equal(e.transient, false);
      assert.match(e.message, /HTTP 4\d\d/);
      return true;
    });
    assert.equal(calls.length, 1);
  }
});

test("a failure that never clears throws after the bounded attempts, naming the cause", async () => {
  const { transport, calls, sleeps } = scripted(
    EMPTY_BODY,
    fail("gh: Server Error (HTTP 502)"),
    EMPTY_BODY,
    ok("{}")
  );
  await assert.rejects(
    ghCall(args, "{}", STATUS_POST, transport),
    /failed after 3 attempts: unexpected end of JSON input/
  );
  assert.equal(calls.length, ATTEMPTS);
  assert.equal(sleeps.length, ATTEMPTS - 1);
  assert.ok(
    sleeps.every((ms) => ms > 0 && ms <= 10_000),
    "the backoff stays short"
  );
});

test("a read with an empty body is retried, never returned as null", async () => {
  const { transport } = scripted(ok(""), ok("[[1],[2]]"));
  assert.deepEqual(await ghCall(["api", "x"], undefined, READ, transport), [[1], [2]]);
  const never = scripted(ok(""), ok(""), ok(""));
  const read = ghCall(["api", "x"], undefined, READ, never.transport);
  await assert.rejects(read, /empty response body/);
});

test("a call not safe to repeat (a comment) runs once, even on a transient failure", async () => {
  const { transport, calls } = scripted(EMPTY_BODY, ok("{}"));
  const post = ghCall(args, "{}", COMMENT_POST, transport);
  await assert.rejects(post, /unexpected end of JSON input/);
  assert.equal(calls.length, 1);
});
