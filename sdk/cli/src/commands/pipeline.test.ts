/**
 * `oxyc pipeline status | run | reset | rewind`, driven with
 * `globalThis.fetch` stubbed (`testing/stub-fetch.ts`).
 */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Context } from "../context/resolve.js";
import { stubFetch } from "../testing/stub-fetch.js";
import { setAssumeYes } from "../ui/confirm.js";
import { CliError, ExitCode } from "../util/errors.js";
import {
  type PipelineStatus,
  renderStatus,
  runPipelineReset,
  runPipelineRewind,
  runPipelineRun,
  runPipelineStatus,
  STAFF_ONLY_HINT
} from "./pipeline.js";

const TARGET = "https://oxy.test";
const APP_ID = "a1a1a1a1-2222-3333-4444-555555555555";
const PROD = `/api/customer-apps/${APP_ID}/environments/production/pipelines`;
const STAGING = `/api/customer-apps/${APP_ID}/environments/staging/pipelines`;
const RUN_ID = "0b0b0b0b-1111-2222-3333-444444444444";

function fakeContext(bearer = "tok"): Context {
  return {
    cwd: "/tmp",
    flags: { env: "production", apiKeyEnv: "OXY_API_KEY" },
    target: () => TARGET,
    env: () => ({ target: TARGET, orgSlug: undefined }) as ReturnType<Context["env"]>,
    bearer: async () => bearer,
    maybeBearer: async () => bearer,
    storedBearer: () => bearer,
    async credential() {
      return { token: bearer, source: "env" };
    },
    serviceAccount: () => undefined,
    apiKey: () => undefined,
    customer: () => undefined,
    repoDir: () => undefined,
    placeholders: () => ({}),
    withEnv: () => fakeContext(bearer)
  };
}

const APPS = {
  "GET /api/customer-apps?limit=100&offset=0": () => ({
    status: 200,
    body: { items: [{ id: APP_ID, slug: "kept", org_slug: "acme" }], next_offset: null }
  })
};

const GITHUB: PipelineStatus = {
  name: "github",
  source: "pull-github",
  problem: null,
  running: false,
  liveRuns: [],
  lastRun: {
    id: RUN_ID,
    kind: "incremental",
    trigger: "scheduled",
    status: "failed",
    createdAt: "2026-12-30T07:59:58Z",
    startedAt: "2026-12-30T08:00:00Z",
    finishedAt: "2026-12-30T08:01:30.5Z",
    pagesDone: 3,
    currentResource: "issues",
    coalescedFires: 0,
    rowsByTable: { issues: 100, issues__labels: 20 },
    errorCode: "source_failed",
    errorText: "HTTP 502 from the source"
  },
  schedule: {
    cron: "0 * * * *",
    timezone: "UTC",
    enabled: true,
    nextRunAt: "2026-12-30T09:00:00Z",
    lastFiredAt: "2026-12-30T08:00:00Z",
    lastError: null
  },
  resources: [
    {
      name: "issues",
      disposition: "merge",
      cursor: { present: true, bytes: 22 },
      epoch: 1,
      version: 4,
      tables: ["issues", "issues__labels"],
      updatedAt: "2026-12-30T08:01:30Z"
    },
    {
      name: "pulls",
      disposition: "append",
      cursor: { present: false, bytes: 0 },
      epoch: 0,
      version: 0,
      tables: [],
      updatedAt: null
    }
  ]
};

let stdout: string[];
let stderr: string[];

beforeEach(() => {
  stdout = [];
  stderr = [];
  vi.spyOn(process.stdout, "write").mockImplementation((chunk) => {
    stdout.push(String(chunk));
    return true;
  });
  vi.spyOn(process.stderr, "write").mockImplementation((chunk) => {
    stderr.push(String(chunk));
    return true;
  });
});

afterEach(() => {
  setAssumeYes(false);
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

const printed = () => stdout.join("");
const caught = async (run: Promise<unknown>): Promise<CliError> => {
  const e = await run.then(
    () => undefined,
    (caughtError: unknown) => caughtError
  );
  expect(e).toBeInstanceOf(CliError);
  return e as CliError;
};

describe("oxyc pipeline status", () => {
  it("renders every pipeline: last run and its error, schedule, cursor sizes", async () => {
    stubFetch(TARGET, {
      ...APPS,
      [`GET ${PROD}`]: () => ({
        status: 200,
        body: { environment: "production", pipelines: [GITHUB] }
      })
    });
    await runPipelineStatus(fakeContext(), "acme/kept", undefined, { json: false });
    expect(printed()).toBe(
      [
        "github  source pull-github",
        "  state: idle",
        `  last run: incremental failed (scheduled) ${RUN_ID}: started 2026-12-30 08:00:00, finished 2026-12-30 08:01:30, 3 pages, 120 rows`,
        "  error: source_failed: HTTP 502 from the source",
        "  schedule: 0 * * * * (UTC), next 2026-12-30 09:00:00 UTC",
        "  resources:",
        "  issues (merge): cursor 22 B, epoch 1, issues, issues__labels, saved 2026-12-30 08:01:30",
        "  pulls (append): no cursor, epoch 0, no tables yet, saved —",
        ""
      ].join("\n")
    );
  });

  it("names a live run and an unscheduled pipeline", () => {
    const live = {
      ...GITHUB,
      running: true,
      schedule: null,
      liveRuns: [
        {
          ...(GITHUB.lastRun as NonNullable<PipelineStatus["lastRun"]>),
          status: "queued",
          trigger: "manual",
          startedAt: null,
          finishedAt: null,
          pagesDone: 0,
          rowsByTable: {},
          errorCode: null,
          errorText: null
        }
      ]
    };
    const text = renderStatus(live);
    expect(text).toContain("  state: running");
    expect(text).toContain(
      `  live: incremental queued (manual) ${RUN_ID}: queued 2026-12-30 07:59:58, at issues, 0 pages, 0 rows`
    );
    expect(text).toContain("  schedule: none (runs only when asked)");
  });

  it("shows a live run's failing page: code, resource, attempt, when and line", () => {
    const live = {
      ...GITHUB,
      running: true,
      liveRuns: [
        {
          ...(GITHUB.lastRun as NonNullable<PipelineStatus["lastRun"]>),
          status: "queued",
          startedAt: null,
          finishedAt: null,
          pagesDone: 0,
          rowsByTable: {},
          errorCode: null,
          errorText: null,
          lastPageError: {
            code: "load_failed",
            message: "Destination error: connection reset",
            resource: "issues",
            attempt: 2,
            at: "2026-12-31T10:00:05.25Z"
          }
        }
      ]
    };
    const lines = renderStatus(live).split("\n");
    const at = lines.findIndex((l) => l.startsWith("  live: "));
    expect(lines[at + 1]).toBe(
      "  page error: load_failed on issues, attempt 2, at 2026-12-31 10:00:05: Destination error: connection reset"
    );
  });

  it("shows the attempt that ended the last run beside the run's error", () => {
    const ended = {
      ...GITHUB,
      lastRun: {
        ...(GITHUB.lastRun as NonNullable<PipelineStatus["lastRun"]>),
        errorCode: "load_failed",
        errorText: "Destination error: connection reset",
        lastPageError: {
          code: "load_failed",
          message: "Destination error: connection reset",
          resource: "issues",
          attempt: 6,
          at: "2026-12-31T10:02:40Z"
        }
      }
    };
    const text = renderStatus(ended);
    expect(text).toContain("  error: load_failed: Destination error: connection reset\n");
    expect(text).toContain(
      "  page error: load_failed on issues, attempt 6, at 2026-12-31 10:02:40: Destination error: connection reset"
    );
  });

  it("prints no page error line when the server sends none or predates the field", () => {
    expect(GITHUB.lastRun).not.toHaveProperty("lastPageError");
    expect(renderStatus(GITHUB)).not.toContain("page error");
    const none = {
      ...GITHUB,
      lastRun: {
        ...(GITHUB.lastRun as NonNullable<PipelineStatus["lastRun"]>),
        lastPageError: null
      }
    };
    expect(renderStatus(none)).not.toContain("page error");
  });

  it("reads one pipeline of the named environment, and --json passes the answer through", async () => {
    const calls = stubFetch(TARGET, {
      ...APPS,
      [`GET ${STAGING}/github`]: () => ({ status: 200, body: GITHUB })
    });
    await runPipelineStatus(fakeContext(), "acme/kept", "github", {
      appEnv: "staging",
      json: true
    });
    expect(JSON.parse(printed())).toEqual(GITHUB);
    expect(calls.at(-1)?.path).toBe(`${STAGING}/github`);
  });

  it("says so when the build declares no pipeline", async () => {
    stubFetch(TARGET, {
      ...APPS,
      [`GET ${PROD}`]: () => ({ status: 200, body: { environment: "production", pipelines: [] } })
    });
    await runPipelineStatus(fakeContext(), "acme/kept", undefined, { json: false });
    expect(printed()).toBe("");
    expect(stderr.join("")).toContain(
      "no pipelines: the production environment's build declares none"
    );
  });

  it("carries the server's 404 pipeline_not_found as exit 5", async () => {
    stubFetch(TARGET, {
      ...APPS,
      [`GET ${PROD}/nope`]: () => ({
        status: 404,
        body: { error: "pipeline_not_found", message: 'no pipeline "nope"' }
      })
    });
    const e = await caught(runPipelineStatus(fakeContext(), "acme/kept", "nope", { json: false }));
    expect(e.code).toBe(ExitCode.NOT_FOUND);
  });

  it("refuses a bad name or --app-env, and a sandbox agent token, before any request", async () => {
    const calls = stubFetch(TARGET, {});
    for (const run of [
      runPipelineStatus(fakeContext(), "acme/kept", "Bad-Name", { json: false }),
      runPipelineStatus(fakeContext(), "acme/kept", undefined, { appEnv: "nope!", json: false }),
      runPipelineStatus(fakeContext("oxy_sbx_abc"), "acme/kept", undefined, { json: false }),
      runPipelineStatus(fakeContext("oxy_sbx_abc"), "acme/kept", undefined, {
        appEnv: "dev-a1",
        json: false
      })
    ]) {
      expect((await caught(run)).code).toBe(ExitCode.USAGE);
    }
    expect(calls).toEqual([]);
  });
});

describe("oxyc pipeline run", () => {
  const accepted = (joined: boolean) => ({
    runId: RUN_ID,
    kind: "incremental",
    pipeline: "github",
    environment: "production",
    joined
  });

  it("starts a run", async () => {
    const calls = stubFetch(TARGET, {
      ...APPS,
      [`POST ${PROD}/github/run`]: () => ({ status: 202, body: accepted(false) })
    });
    await runPipelineRun(fakeContext(), "acme/kept", "github", { json: false });
    expect(printed()).toBe(`started run ${RUN_ID}\n`);
    expect(calls.at(-1)?.body).toBeUndefined();
  });

  it("names the live run when one is already going, and exits 0", async () => {
    stubFetch(TARGET, {
      ...APPS,
      [`POST ${PROD}/github/run`]: () => ({ status: 200, body: accepted(true) })
    });
    await runPipelineRun(fakeContext(), "acme/kept", "github", { json: false });
    expect(printed()).toBe(`already running: run ${RUN_ID} (no second run started)\n`);
  });

  it("--json prints the server's answer", async () => {
    stubFetch(TARGET, {
      ...APPS,
      [`POST ${PROD}/github/run`]: () => ({ status: 200, body: accepted(true) })
    });
    await runPipelineRun(fakeContext(), "acme/kept", "github", { json: true });
    expect(JSON.parse(printed())).toEqual(accepted(true));
  });

  it("carries 409 control_in_progress as exit 6 and a 503 as exit 7", async () => {
    stubFetch(TARGET, {
      ...APPS,
      [`POST ${PROD}/github/run`]: () => ({
        status: 409,
        body: { error: "control_in_progress", message: "a reset is queued" }
      }),
      [`POST ${PROD}/slack/run`]: () => ({
        status: 503,
        body: { error: "pipeline_lookup_failed", message: "retry shortly" }
      })
    });
    const busy = await caught(
      runPipelineRun(fakeContext(), "acme/kept", "github", { json: false })
    );
    expect(busy.code).toBe(ExitCode.REQUEST);
    const down = await caught(runPipelineRun(fakeContext(), "acme/kept", "slack", { json: false }));
    expect(down.code).toBe(ExitCode.UNAVAILABLE);
  });

  it("refuses a sandbox agent token before any request", async () => {
    const calls = stubFetch(TARGET, {});
    const e = await caught(
      runPipelineRun(fakeContext("oxy_sbx_abc"), "acme/kept", "github", {
        appEnv: "dev-a1",
        json: false
      })
    );
    expect(e.code).toBe(ExitCode.USAGE);
    expect(calls).toEqual([]);
  });
});

describe("oxyc pipeline reset", () => {
  const routes = (onReset: (body: string | undefined) => void) => ({
    ...APPS,
    [`GET ${PROD}/github`]: () => ({ status: 200, body: GITHUB }),
    [`POST ${PROD}/github/reset`]: (c: { body?: string }) => {
      onReset(c.body);
      return {
        status: 202,
        body: { runId: RUN_ID, kind: "reset", pipeline: "github", environment: "production" }
      };
    }
  });

  it("refuses with no terminal and no --yes (exit 8), after naming what it would drop", async () => {
    let reset = false;
    stubFetch(
      TARGET,
      routes(() => {
        reset = true;
      })
    );
    const e = await caught(runPipelineReset(fakeContext(), "acme/kept", "github", { json: false }));
    expect(e.code).toBe(ExitCode.REFUSED);
    expect(reset).toBe(false);
    expect(stderr.join("")).toContain(
      "these tables are dropped with their rows: issues, issues__labels."
    );
  });

  it("with --yes posts the confirmation and prints the queued run", async () => {
    setAssumeYes(true);
    let sent: string | undefined;
    stubFetch(
      TARGET,
      routes((body) => {
        sent = body;
      })
    );
    await runPipelineReset(fakeContext(), "acme/kept", "github", { json: false });
    expect(JSON.parse(sent ?? "{}")).toEqual({ confirm: "github" });
    expect(printed()).toBe(`reset queued: run ${RUN_ID}\n`);
  });

  it("stops at a missing pipeline before asking (exit 5)", async () => {
    setAssumeYes(true);
    stubFetch(TARGET, { ...APPS });
    const e = await caught(runPipelineReset(fakeContext(), "acme/kept", "github", { json: false }));
    expect(e.code).toBe(ExitCode.NOT_FOUND);
  });
});

describe("oxyc pipeline rewind", () => {
  const route = (onRewind: (body: string | undefined) => void) => ({
    ...APPS,
    [`POST ${PROD}/github/rewind`]: (c: { body?: string }) => {
      onRewind(c.body);
      return {
        status: 202,
        body: { runId: RUN_ID, kind: "rewind", pipeline: "github", environment: "production" }
      };
    }
  });

  it("sends the named resources, the cursor and --force", async () => {
    let sent: string | undefined;
    stubFetch(
      TARGET,
      route((body) => {
        sent = body;
      })
    );
    await runPipelineRewind(fakeContext(), "acme/kept", "github", {
      json: false,
      resources: ["issues"],
      cursor: '{"since":"2026-12-01"}',
      force: true
    });
    expect(JSON.parse(sent ?? "{}")).toEqual({
      resources: ["issues"],
      to: { cursor: { since: "2026-12-01" } },
      force: true
    });
    expect(printed()).toBe(
      `rewind of issues queued: run ${RUN_ID} (the next run pulls from there)\n`
    );
  });

  it("--clear sends a null cursor for every resource", async () => {
    let sent: string | undefined;
    stubFetch(
      TARGET,
      route((body) => {
        sent = body;
      })
    );
    await runPipelineRewind(fakeContext(), "acme/kept", "github", {
      json: false,
      resources: [],
      clear: true
    });
    expect(JSON.parse(sent ?? "{}")).toEqual({ to: { cursor: null } });
  });

  it("refuses no target, both targets, or a cursor that is not JSON, before any request", async () => {
    const calls = stubFetch(TARGET, {});
    for (const flags of [
      { json: false, resources: [] },
      { json: false, resources: [], cursor: "1", clear: true },
      { json: false, resources: [], cursor: "{since" }
    ]) {
      const e = await caught(runPipelineRewind(fakeContext(), "acme/kept", "github", flags));
      expect(e.code).toBe(ExitCode.USAGE);
    }
    expect(calls).toEqual([]);
  });

  it("carries 409 rewind_would_duplicate as exit 6", async () => {
    stubFetch(TARGET, {
      ...APPS,
      [`POST ${PROD}/github/rewind`]: () => ({
        status: 409,
        body: { error: "rewind_would_duplicate", message: "pass force" }
      })
    });
    const e = await caught(
      runPipelineRewind(fakeContext(), "acme/kept", "github", {
        json: false,
        resources: [],
        clear: true
      })
    );
    expect(e.code).toBe(ExitCode.REQUEST);
  });
});

describe("oxyc pipeline is staff only", () => {
  it("names the cause when the app lookup answers a bare 403, and exits 4", async () => {
    const calls = stubFetch(TARGET, {
      "GET /api/customer-apps?limit=100&offset=0": () => ({ status: 403, text: "" })
    });
    const e = await caught(
      runPipelineStatus(fakeContext(), "acme/kept", undefined, { json: false })
    );
    expect(e.code).toBe(ExitCode.AUTH);
    expect(e.message).toMatch(/^403 /);
    expect(e.hint).toBe(
      "`oxyc pipeline` needs Oxy staff access (a platform App Operator grant); an app's own admins can't use it yet."
    );
    expect(e.hint).toBe(STAFF_ONLY_HINT);
    expect(e.remedy).toContain("oxyc assume end");
    expect(calls).toHaveLength(1);
  });

  it("names the cause when a pipeline route answers a bare 403", async () => {
    stubFetch(TARGET, {
      ...APPS,
      [`POST ${PROD}/github/run`]: () => ({ status: 403, text: "" })
    });
    const e = await caught(runPipelineRun(fakeContext(), "acme/kept", "github", { json: false }));
    expect(e.code).toBe(ExitCode.AUTH);
    expect(e.hint).toBe(STAFF_ONLY_HINT);
  });

  it("leaves a 403 that says why alone: non_production_refused is not the staff cause", async () => {
    const STAGING_RUN = `${STAGING}/github/run`;
    stubFetch(TARGET, {
      ...APPS,
      [`POST ${STAGING_RUN}`]: () => ({
        status: 403,
        body: {
          error: "non_production_refused",
          message:
            "the staging environment is open to Oxy staff who may open this app's non-production environments"
        }
      })
    });
    const e = await caught(
      runPipelineRun(fakeContext(), "acme/kept", "github", { appEnv: "staging", json: false })
    );
    expect(e.code).toBe(ExitCode.AUTH);
    expect(e.hint).not.toBe(STAFF_ONLY_HINT);
    expect(e.detail).toContain("non_production_refused");
  });

  it("leaves a 401 as it was: not signed in is not the staff cause", async () => {
    stubFetch(TARGET, {
      "GET /api/customer-apps?limit=100&offset=0": () => ({ status: 401, text: "" })
    });
    const e = await caught(
      runPipelineStatus(fakeContext(), "acme/kept", undefined, { json: false })
    );
    expect(e.code).toBe(ExitCode.AUTH);
    expect(e.hint).not.toBe(STAFF_ONLY_HINT);
  });
});
