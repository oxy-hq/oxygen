/**
 * `oxyc apps pause | resume | pauses | failures`, driven with `globalThis.fetch`
 * stubbed by a route table, as `apps-domains.test.ts` does.
 *
 * Pinned: the request each flag combination sends (method, path, body, with
 * `until` from `--for` computed against a PINNED clock), the usage errors
 * raised before any request, the table for a fixture body, `--json`, and the
 * exit code for a 404 and a 401.
 */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Context } from "../context/resolve.js";
import { CliError, ExitCode } from "../util/errors.js";
import {
  parseSpan,
  runAppsDiscardHeld,
  runAppsFailures,
  runAppsPause,
  runAppsPauses,
  runAppsResume
} from "./apps-pauses.js";

const TARGET = "https://oxy.test";
const APP_ID = "aaaaaaaa-1111-4111-8111-111111111111";
const APP = "acme/store";
const LISTING = "/api/customer-apps?limit=100&offset=0";
const ACCESS = `/api/customer-apps/${APP_ID}/functions-access`;
const SUMMARY = "/api/customer-apps/function-failures/summary";
const NOW = "2026-12-20T10:00:00.000Z";

function fakeContext(env = "production"): Context {
  return {
    cwd: "/tmp",
    flags: { env, apiKeyEnv: "OXY_API_KEY" },
    target: () => TARGET,
    env: () => ({ target: TARGET, orgSlug: undefined }) as ReturnType<Context["env"]>,
    bearer: async () => "tok",
    maybeBearer: async () => "tok",
    storedBearer: () => "tok",
    async credential() {
      return { token: await this.bearer(), source: "env" };
    },
    serviceAccount: () => undefined,
    apiKey: () => undefined,
    customer: () => undefined,
    repoDir: () => undefined,
    placeholders: () => ({}),
    withEnv: () => fakeContext(env)
  } as Context;
}

interface Reply {
  status: number;
  body?: unknown;
}

/** One handler per `METHOD path`; anything else answers 404. Bodies sent are recorded. */
function stubFetch(routes: Record<string, () => Reply>, calls: string[], sent: unknown[] = []) {
  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: string | URL, init?: RequestInit) => {
      const key = `${(init?.method ?? "GET").toUpperCase()} ${String(input).replace(TARGET, "")}`;
      calls.push(key);
      if (typeof init?.body === "string") sent.push(JSON.parse(init.body));
      const handler = routes[key];
      if (!handler) return new Response(JSON.stringify({ error: "no stub" }), { status: 404 });
      const { status, body } = handler();
      if (body === undefined) return new Response(null, { status });
      return new Response(JSON.stringify(body), { status });
    })
  );
}

function capture(): { stdout: () => string; stderr: () => string } {
  const chunks = { out: [] as string[], err: [] as string[] };
  vi.spyOn(process.stdout, "write").mockImplementation((chunk) => {
    chunks.out.push(String(chunk));
    return true;
  });
  vi.spyOn(process.stderr, "write").mockImplementation((chunk) => {
    chunks.err.push(String(chunk));
    return true;
  });
  return { stdout: () => chunks.out.join(""), stderr: () => chunks.err.join("") };
}

async function failure(run: Promise<void>): Promise<CliError> {
  const cause = await run.then(
    () => undefined,
    (e: unknown) => e
  );
  expect(cause).toBeInstanceOf(CliError);
  return cause as CliError;
}

const appRow = {
  id: APP_ID,
  slug: "store",
  name: "store",
  org_id: "org",
  org_slug: "acme",
  project_id: "project",
  branch: "main",
  source_repo: "oxy-hq/customer-apps",
  status: "created",
  url: `${TARGET}/customer-apps/acme/store/`,
  published_at: "2026-09-10T08:00:00+00:00",
  created_at: "2026-09-01T00:00:00+00:00",
  updated_at: "2026-09-01T00:00:00+00:00"
};

/** The listing, so `<app>` resolves, plus whatever the test adds. */
function routes(extra: Record<string, () => Reply>): Record<string, () => Reply> {
  return {
    [`GET ${LISTING}`]: () => ({ status: 200, body: { items: [appRow], next_offset: null } }),
    ...extra
  };
}

const ENTRY = {
  scope: "all",
  reason: "bad deploy",
  by: "ana@oxy.tech",
  at: "2026-12-20T03:00:00Z",
  until: null
};
const STATE = {
  paused: true,
  pause: ENTRY,
  functions: {
    "sync-menu": { ...ENTRY, scope: "schedule", reason: "loops", until: "2026-12-20T09:00:00Z" }
  }
};

let calls: string[];
let sent: unknown[];
beforeEach(() => {
  calls = [];
  sent = [];
  vi.useFakeTimers({ toFake: ["Date"] });
  vi.setSystemTime(new Date(NOW));
});
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

function putRoutes(path: string, status = 200): Record<string, () => Reply> {
  return routes({ [`PUT ${path}`]: () => ({ status, body: STATE }) });
}

describe("parseSpan", () => {
  it("reads minutes, hours and days, and refuses the rest", () => {
    expect(parseSpan("--for", "30m")).toBe(1_800_000);
    expect(parseSpan("--for", "2h")).toBe(7_200_000);
    expect(parseSpan("--for", "1d")).toBe(86_400_000);
    for (const bad of ["60", "0m", "1w", "h", "-1h"]) {
      expect(() => parseSpan("--for", bad)).toThrow(/invalid --for/);
    }
  });
});

describe("apps pause", () => {
  it("pauses the whole app with no body but paused when no flag is given", async () => {
    stubFetch(putRoutes(ACCESS), calls, sent);
    const io = capture();
    await runAppsPause(fakeContext(), APP, {});
    expect(calls).toContain(`PUT ${ACCESS}`);
    expect(sent).toEqual([{ paused: true }]);
    expect(io.stdout()).toContain("Paused all functions of acme/store");
  });

  it("sends the reason and an until computed from the pinned clock", async () => {
    stubFetch(putRoutes(ACCESS), calls, sent);
    capture();
    await runAppsPause(fakeContext(), APP, { reason: "  bad deploy ", for: "2h" });
    expect(sent).toEqual([
      { paused: true, reason: "bad deploy", until: "2026-12-20T12:00:00.000Z" }
    ]);
  });

  it("pauses one function with scope all by default", async () => {
    stubFetch(putRoutes(`${ACCESS}/post-je`), calls, sent);
    capture();
    await runAppsPause(fakeContext(), APP, { function: "post-je", reason: "loops", for: "30m" });
    expect(calls).toContain(`PUT ${ACCESS}/post-je`);
    expect(sent).toEqual([
      { paused: true, scope: "all", reason: "loops", until: "2026-12-20T10:30:00.000Z" }
    ]);
  });

  it("--schedule-only sends scope schedule", async () => {
    stubFetch(putRoutes(`${ACCESS}/post-je`), calls, sent);
    capture();
    await runAppsPause(fakeContext(), APP, {
      function: "post-je",
      reason: "loops",
      scheduleOnly: true,
      for: "1d"
    });
    expect(sent).toEqual([
      { paused: true, scope: "schedule", reason: "loops", until: "2026-12-21T10:00:00.000Z" }
    ]);
  });

  it("--json prints the server's body", async () => {
    stubFetch(putRoutes(ACCESS), calls, sent);
    const io = capture();
    await runAppsPause(fakeContext(), APP, { json: true });
    expect(JSON.parse(io.stdout())).toEqual(STATE);
  });

  it("refuses bad invocations as USAGE before any request", async () => {
    stubFetch({}, calls);
    const cases: Array<[string, Parameters<typeof runAppsPause>[2]]> = [
      [APP, { scheduleOnly: true, reason: "x" }],
      [APP, { function: "post-je" }],
      [APP, { function: "Bad_Name", reason: "x" }],
      [APP, { reason: "x", for: "soon" }],
      [APP, { reason: "x".repeat(501) }],
      ["not-an-app", { reason: "x" }]
    ];
    for (const [app, flags] of cases) {
      const e = await failure(runAppsPause(fakeContext(), app, flags));
      expect(e.code).toBe(ExitCode.USAGE);
    }
    expect(calls).toEqual([]);
  });

  it("maps a 404 to NOT_FOUND and a 401 to AUTH", async () => {
    stubFetch(putRoutes(ACCESS, 404), calls);
    expect((await failure(runAppsPause(fakeContext(), APP, {}))).code).toBe(ExitCode.NOT_FOUND);
    stubFetch(putRoutes(ACCESS, 401), calls);
    expect((await failure(runAppsPause(fakeContext(), APP, {}))).code).toBe(ExitCode.AUTH);
  });
});

describe("apps resume", () => {
  it("resumes the app", async () => {
    stubFetch(putRoutes(ACCESS), calls, sent);
    const io = capture();
    await runAppsResume(fakeContext(), APP, {});
    expect(sent).toEqual([{ paused: false }]);
    expect(io.stdout()).toContain("Resumed all functions of acme/store");
  });

  it("resumes one function on its own route", async () => {
    stubFetch(putRoutes(`${ACCESS}/post-je`), calls, sent);
    capture();
    await runAppsResume(fakeContext(), APP, { function: "post-je" });
    expect(calls).toContain(`PUT ${ACCESS}/post-je`);
    expect(sent).toEqual([{ paused: false }]);
  });

  it("maps a 404 to NOT_FOUND", async () => {
    stubFetch(putRoutes(ACCESS, 404), calls);
    expect((await failure(runAppsResume(fakeContext(), APP, {}))).code).toBe(ExitCode.NOT_FOUND);
  });

  it("--discard-queued asks for the held runs to be dropped and says how many were", async () => {
    stubFetch(
      routes({ [`PUT ${ACCESS}`]: () => ({ status: 200, body: { ...STATE, discarded: 3 } }) }),
      calls,
      sent
    );
    const io = capture();
    await runAppsResume(fakeContext(), APP, { discardQueued: true });
    expect(sent).toEqual([{ paused: false, discardQueued: true }]);
    expect(io.stdout()).toContain("discarded 3 queued runs");
  });

  it("refuses --discard-queued with --function before any request", async () => {
    stubFetch(putRoutes(ACCESS), calls);
    const err = await failure(
      runAppsResume(fakeContext(), APP, { function: "post-je", discardQueued: true })
    );
    expect(err.code).toBe(ExitCode.USAGE);
    expect(calls).toEqual([]);
  });
});

describe("apps discard-held", () => {
  const DISCARD = "/api/admin/internal-jobs/org-pauses/org/discard";

  it("finds the org by its slug and drops what the switch holds", async () => {
    stubFetch(
      routes({ [`POST ${DISCARD}`]: () => ({ status: 200, body: { apps: 2, discarded: 5 } }) }),
      calls
    );
    const io = capture();
    await runAppsDiscardHeld(fakeContext(), "acme", {});
    expect(calls).toContain(`POST ${DISCARD}`);
    expect(io.stdout()).toContain("Discarded 5 queued runs");
    expect(io.stdout()).toContain("still paused");
  });

  it("takes an org id as it is", async () => {
    const id = "bbbbbbbb-2222-4222-8222-222222222222";
    const path = `/api/admin/internal-jobs/org-pauses/${id}/discard`;
    stubFetch(
      { [`POST ${path}`]: () => ({ status: 200, body: { apps: 1, discarded: 0 } }) },
      calls
    );
    const io = capture();
    await runAppsDiscardHeld(fakeContext(), id, { json: true });
    expect(calls).toEqual([`POST ${path}`]);
    expect(JSON.parse(io.stdout())).toEqual({ apps: 1, discarded: 0 });
  });

  it("maps an org the switch does not hold (404) to NOT_FOUND", async () => {
    stubFetch(routes({}), calls);
    expect((await failure(runAppsDiscardHeld(fakeContext(), "acme", {}))).code).toBe(
      ExitCode.NOT_FOUND
    );
  });
});

describe("apps pauses", () => {
  const read = routes({ [`GET ${ACCESS}`]: () => ({ status: 200, body: STATE }) });

  it("prints the app line, then one line per paused function", async () => {
    stubFetch(read, calls);
    const io = capture();
    await runAppsPauses(fakeContext(), APP, false);
    const text = io.stdout();
    expect(text).toContain("acme/store: functions PAUSED");
    expect(text).toContain('"bad deploy"');
    expect(text).toContain("by ana@oxy.tech");
    expect(text).toContain("sync-menu");
    expect(text).toContain("schedule");
    expect(text).toContain("loops");
    expect(text).toContain("2026-12-20 09:00");
  });

  it("says so when nothing is paused", async () => {
    stubFetch(
      routes({
        [`GET ${ACCESS}`]: () => ({
          status: 200,
          body: { paused: false, pause: null, functions: {} }
        })
      }),
      calls
    );
    const io = capture();
    await runAppsPauses(fakeContext(), APP, false);
    expect(io.stdout()).toContain("functions running");
    expect(io.stdout()).toContain("no function is paused on its own");
  });

  it("--json is the body", async () => {
    stubFetch(read, calls);
    const io = capture();
    await runAppsPauses(fakeContext(), APP, true);
    expect(JSON.parse(io.stdout())).toEqual(STATE);
  });

  it("maps a 404 to NOT_FOUND and a 401 to AUTH", async () => {
    stubFetch(routes({ [`GET ${ACCESS}`]: () => ({ status: 404 }) }), calls);
    expect((await failure(runAppsPauses(fakeContext(), APP, false))).code).toBe(ExitCode.NOT_FOUND);
    stubFetch(routes({ [`GET ${ACCESS}`]: () => ({ status: 401 }) }), calls);
    expect((await failure(runAppsPauses(fakeContext(), APP, false))).code).toBe(ExitCode.AUTH);
  });
});

describe("apps failures", () => {
  const SINCE_DEFAULT = encodeURIComponent("2026-12-19T10:00:00.000Z");
  const body = {
    since: "2026-12-19T10:00:00Z",
    until: NOW,
    groups: [
      {
        org_id: "org",
        org_slug: "acme",
        app_id: APP_ID,
        app_slug: "store",
        function_name: "post-je",
        failures: 41,
        last_failed_at: "2026-12-20T09:30:00Z",
        kinds: ["host_call", "timeout"],
        sample_error: "ctx.warehouse: failed to convert\nsecond line",
        functions_paused: false,
        function_paused: true
      }
    ],
    total_failures: 57,
    truncated: true
  };

  it("asks for the last 24h by default and prints the table, summary and truncation note", async () => {
    stubFetch(
      routes({ [`GET ${SUMMARY}?since=${SINCE_DEFAULT}`]: () => ({ status: 200, body }) }),
      calls
    );
    const io = capture();
    await runAppsFailures(fakeContext(), {});
    const text = io.stdout();
    expect(text).toContain("41");
    expect(text).toContain("acme/store");
    expect(text).toContain("post-je");
    expect(text).toContain("host_call, timeout");
    expect(text).toContain("paused");
    expect(text).toContain("ctx.warehouse: failed to convert");
    expect(text).not.toContain("second line");
    expect(io.stderr()).toContain("57 failures across 1 function");
    expect(io.stderr()).toContain("TRUNCATED");
  });

  it("counts one failure as one failure", async () => {
    const one = { ...body, groups: [{ ...body.groups[0], failures: 1 }], total_failures: 1 };
    stubFetch(
      routes({ [`GET ${SUMMARY}?since=${SINCE_DEFAULT}`]: () => ({ status: 200, body: one }) }),
      calls
    );
    const io = capture();
    await runAppsFailures(fakeContext(), {});
    expect(io.stderr()).toContain("1 failure across 1 function since");
  });

  it("--app sends app_id and --since is subtracted from the pinned clock", async () => {
    const since = encodeURIComponent("2026-12-20T04:00:00.000Z");
    stubFetch(
      routes({
        [`GET ${SUMMARY}?since=${since}&app_id=${APP_ID}`]: () => ({ status: 200, body })
      }),
      calls
    );
    capture();
    await runAppsFailures(fakeContext(), { app: APP, since: "6h" });
    expect(calls.some((c) => c.includes(`app_id=${APP_ID}`))).toBe(true);
  });

  it("--org resolves the slug to the org id from the listing", async () => {
    stubFetch(
      routes({
        [`GET ${SUMMARY}?since=${SINCE_DEFAULT}&org_id=org`]: () => ({ status: 200, body })
      }),
      calls
    );
    capture();
    await runAppsFailures(fakeContext(), { org: "acme" });
    expect(calls.some((c) => c.includes("org_id=org"))).toBe(true);
  });

  it("an unknown --org is NOT_FOUND", async () => {
    stubFetch(routes({}), calls);
    const e = await failure(runAppsFailures(fakeContext(), { org: "nobody" }));
    expect(e.code).toBe(ExitCode.NOT_FOUND);
  });

  it("says so, and succeeds, when nothing failed", async () => {
    stubFetch(
      routes({
        [`GET ${SUMMARY}?since=${SINCE_DEFAULT}`]: () => ({
          status: 200,
          body: { ...body, groups: [], total_failures: 0, truncated: false }
        })
      }),
      calls
    );
    const io = capture();
    await runAppsFailures(fakeContext(), {});
    expect(io.stderr()).toContain("no function failures");
  });

  it("--json is the body", async () => {
    stubFetch(
      routes({ [`GET ${SUMMARY}?since=${SINCE_DEFAULT}`]: () => ({ status: 200, body }) }),
      calls
    );
    const io = capture();
    await runAppsFailures(fakeContext(), { json: true });
    expect(JSON.parse(io.stdout())).toEqual(body);
  });

  it("refuses --since over 7d or malformed as USAGE before any request", async () => {
    stubFetch({}, calls);
    for (const since of ["8d", "169h", "yesterday"]) {
      expect((await failure(runAppsFailures(fakeContext(), { since }))).code).toBe(ExitCode.USAGE);
    }
    expect(calls).toEqual([]);
  });

  it("maps a 404 to NOT_FOUND and a 401 to AUTH", async () => {
    stubFetch(
      routes({ [`GET ${SUMMARY}?since=${SINCE_DEFAULT}`]: () => ({ status: 404 }) }),
      calls
    );
    expect((await failure(runAppsFailures(fakeContext(), {}))).code).toBe(ExitCode.NOT_FOUND);
    stubFetch(
      routes({ [`GET ${SUMMARY}?since=${SINCE_DEFAULT}`]: () => ({ status: 401 }) }),
      calls
    );
    expect((await failure(runAppsFailures(fakeContext(), {}))).code).toBe(ExitCode.AUTH);
  });
});
