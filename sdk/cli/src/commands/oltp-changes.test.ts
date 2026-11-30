/**
 * `oxyc oltp changes resync | interval | sync | status` — the request each
 * makes, what it prints, and its refusals, driven with `globalThis.fetch`
 * stubbed.
 */

import { afterEach, describe, expect, it, vi } from "vitest";
import type { Context } from "../context/resolve.js";
import { type Routes, stubFetch } from "../testing/stub-fetch.js";
import { CliError, ExitCode } from "../util/errors.js";
import {
  type ChangesStatus,
  intervalSeconds,
  type ResyncReport,
  renderStatus,
  runOltpChangesInterval,
  runOltpChangesResync,
  runOltpChangesStatus,
  runOltpChangesSync
} from "./oltp-changes.js";

const TARGET = "https://oxy.test";
const APP_ID = "a1a1a1a1-2222-3333-4444-555555555555";
const RESYNC = `/api/customer-apps/${APP_ID}/oltp-changes/resync`;
const INTERVAL = `/api/customer-apps/${APP_ID}/oltp-changes/interval`;
const SYNC = `/api/customer-apps/${APP_ID}/oltp-changes/sync`;
const STATUS = `/api/customer-apps/${APP_ID}/oltp-changes/status`;
const ORG_ID = "0e0e0e0e-1111-4111-8111-222222222222";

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

const REPORT: ResyncReport = {
  writer: "app_store",
  requested: ["leases"],
  released: ["leases"],
  discarded: [{ table: "leases", rows: 2 }]
};

const STATUS_BODY: ChangesStatus = {
  mark: {
    nudgedAt: "2026-11-30T10:00:00Z",
    drainStartedAt: "2026-11-30T09:55:00Z",
    pendingSince: "2026-11-30T09:58:00Z",
    failures: 0,
    retryAfter: null,
    minIntervalSecs: 300
  },
  holds: [
    { table: null, reason: "no airhouse", since: "2026-11-30T09:00:00Z" },
    { table: "leases", reason: "renamed column", since: "2026-11-30T09:30:00Z" }
  ],
  backlog: null
};

const ROUTES: Routes = {
  "GET /api/customer-apps?limit=100&offset=0": () => ({
    status: 200,
    body: { items: [{ id: APP_ID, slug: "store", org_slug: "acme" }], next_offset: null }
  }),
  [`POST ${RESYNC}`]: () => ({ status: 200, body: REPORT }),
  [`PUT ${INTERVAL}`]: (call) => ({
    status: 200,
    body: { orgId: ORG_ID, seconds: JSON.parse(call.body ?? "{}").seconds }
  }),
  [`POST ${SYNC}`]: () => ({ status: 200, body: { queued: true } }),
  [`GET ${STATUS}`]: () => ({ status: 200, body: STATUS_BODY }),
  [`GET ${STATUS}?backlog=true`]: () => ({
    status: 200,
    body: { ...STATUS_BODY, backlog: { leases: 3, tenants: 0 } }
  })
};

afterEach(() => vi.unstubAllGlobals());

function capture(): { printed: () => string; restore: () => void } {
  let printed = "";
  const out = vi.spyOn(process.stdout, "write").mockImplementation((chunk) => {
    printed += String(chunk);
    return true;
  });
  const errs = vi.spyOn(process.stderr, "write").mockImplementation(() => true);
  return {
    printed: () => printed,
    restore: () => {
      out.mockRestore();
      errs.mockRestore();
    }
  };
}

describe("oltp changes resync", () => {
  it("refuses without --yes and sends nothing", async () => {
    const calls = stubFetch(TARGET, ROUTES);
    const err = (await runOltpChangesResync(fakeContext(), "acme/store", {
      table: "leases"
    }).catch((e: unknown) => e)) as CliError;
    expect(err).toBeInstanceOf(CliError);
    expect(err.code).toBe(ExitCode.REFUSED);
    expect(calls).toEqual([]);
  });

  it("posts table and environment to the app's resync route", async () => {
    const calls = stubFetch(TARGET, ROUTES);
    const out = capture();
    await runOltpChangesResync(fakeContext(), "acme/store", { table: "leases", yes: true });
    out.restore();
    const post = calls.find((c) => c.method === "POST");
    expect(post?.path).toBe(RESYNC);
    expect(JSON.parse(post?.body ?? "")).toEqual({ table: "leases", environment: "production" });
  });

  it("prints each discarded table and its rows", async () => {
    stubFetch(TARGET, ROUTES);
    const out = capture();
    await runOltpChangesResync(fakeContext(), "acme/store", { yes: true });
    out.restore();
    expect(out.printed()).toContain("requested a baseline of: leases");
    expect(out.printed()).toContain("released holds: leases");
    expect(out.printed()).toContain("    leases: 2");
  });

  it("--app-env staging is a usage error", async () => {
    const calls = stubFetch(TARGET, ROUTES);
    const err = (await runOltpChangesResync(fakeContext(), "acme/store", {
      env: "staging",
      yes: true
    }).catch((e: unknown) => e)) as CliError;
    expect(err).toBeInstanceOf(CliError);
    expect(err.code).toBe(ExitCode.USAGE);
    expect(calls).toEqual([]);
  });
});

describe("oltp changes interval", () => {
  it("needs exactly one of --seconds and --clear, and sends nothing otherwise", async () => {
    const calls = stubFetch(TARGET, ROUTES);
    for (const flags of [{}, { seconds: "300", clear: true }]) {
      const err = (await runOltpChangesInterval(fakeContext(), "acme/store", flags).catch(
        (e: unknown) => e
      )) as CliError;
      expect(err).toBeInstanceOf(CliError);
      expect(err.code).toBe(ExitCode.USAGE);
    }
    expect(calls).toEqual([]);
  });

  it("takes whole seconds from 0 to a day", () => {
    expect(intervalSeconds({ seconds: "0" })).toBe(0);
    expect(intervalSeconds({ seconds: " 300 " })).toBe(300);
    expect(intervalSeconds({ seconds: "86400" })).toBe(86_400);
    expect(intervalSeconds({ clear: true })).toBeNull();
    for (const seconds of ["86401", "-1", "5m", "1.5", ""]) {
      expect(() => intervalSeconds({ seconds })).toThrow(CliError);
    }
  });

  it("puts the seconds to the app's interval route, and null for --clear", async () => {
    const calls = stubFetch(TARGET, ROUTES);
    const out = capture();
    await runOltpChangesInterval(fakeContext(), "acme/store", { seconds: "300" });
    await runOltpChangesInterval(fakeContext(), "acme/store", { clear: true });
    out.restore();
    const puts = calls.filter((c) => c.method === "PUT");
    expect(puts.map((c) => c.path)).toEqual([INTERVAL, INTERVAL]);
    expect(puts.map((c) => JSON.parse(c.body ?? ""))).toEqual([
      { seconds: 300 },
      { seconds: null }
    ]);
    expect(out.printed()).toContain(`org ${ORG_ID}: at least 300s between passes`);
    expect(out.printed()).toContain(`org ${ORG_ID}: the relay's own cadence`);
  });
});

describe("oltp changes sync", () => {
  it("posts to the app's sync route with no body and says a pass is queued", async () => {
    const calls = stubFetch(TARGET, ROUTES);
    const out = capture();
    await runOltpChangesSync(fakeContext(), "acme/store", {});
    out.restore();
    const post = calls.find((c) => c.method === "POST");
    expect(post?.path).toBe(SYNC);
    expect(post?.body).toBeUndefined();
    expect(out.printed()).toContain("a relay pass is queued");
  });

  it("--json prints the server's answer", async () => {
    stubFetch(TARGET, ROUTES);
    const out = capture();
    await runOltpChangesSync(fakeContext(), "acme/store", { json: true });
    out.restore();
    expect(JSON.parse(out.printed())).toEqual({ queued: true });
  });
});

describe("oltp changes status", () => {
  it("reads the status without the backlog unless asked", async () => {
    const calls = stubFetch(TARGET, ROUTES);
    const out = capture();
    await runOltpChangesStatus(fakeContext(), "acme/store", {});
    await runOltpChangesStatus(fakeContext(), "acme/store", { backlog: true });
    out.restore();
    const gets = calls.filter((c) => c.path.startsWith(STATUS)).map((c) => c.path);
    expect(gets).toEqual([STATUS, `${STATUS}?backlog=true`]);
  });

  it("prints the mark, the holds and, asked, the backlog", () => {
    const shown = renderStatus({ ...STATUS_BODY, backlog: { leases: 3 } });
    expect(shown).toContain("interval: 300s");
    expect(shown).toContain("waiting since: 2026-11-30T09:58:00Z");
    expect(shown).toContain("(the whole writer)");
    expect(shown).toContain("renamed column");
    expect(shown).toContain("backlog:");
    expect(shown).toContain("leases");
    expect(renderStatus(STATUS_BODY)).not.toContain("backlog");
    expect(renderStatus({ mark: null, holds: [], backlog: {} })).toBe(
      "mark: none (never nudged, no interval set)\nholds: none\nbacklog: nothing waiting"
    );
  });

  it("--json prints the server's status", async () => {
    stubFetch(TARGET, ROUTES);
    const out = capture();
    await runOltpChangesStatus(fakeContext(), "acme/store", { json: true });
    out.restore();
    expect(JSON.parse(out.printed())).toEqual(STATUS_BODY);
  });
});
