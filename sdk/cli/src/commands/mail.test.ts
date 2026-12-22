/**
 * `oxyc mail …` — address, deliver, held, release, discard — driven with
 * `globalThis.fetch` stubbed (`testing/stub-fetch.ts`).
 */

import { mkdtempSync, rmSync, truncateSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Context } from "../context/resolve.js";
import { stubFetch } from "../testing/stub-fetch.js";
import { CliError, ExitCode } from "../util/errors.js";
import {
  MAIL_MAX_BYTES,
  runMailAddress,
  runMailDeliver,
  runMailDiscard,
  runMailHeld,
  runMailRelease
} from "./mail.js";

const TARGET = "https://oxy.test";
const APP_ID = "a1a1a1a1-2222-3333-4444-555555555555";
const MAIL = `/api/customer-apps/${APP_ID}/mail`;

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
    body: { items: [{ id: APP_ID, slug: "receipts", org_slug: "acme" }], next_offset: null }
  })
};

let dir: string;
let stdout: string[];
let stderr: string[];

beforeEach(() => {
  dir = mkdtempSync(join(tmpdir(), "oxyc-mail-"));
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
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  rmSync(dir, { recursive: true, force: true });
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

function eml(name = "receipt.eml", text = "From: a@b.example\r\nSubject: hi\r\n\r\nbody\r\n") {
  const file = join(dir, name);
  writeFileSync(file, text);
  return file;
}

describe("oxyc mail address", () => {
  it("prints the address of the named environment", async () => {
    const calls = stubFetch(TARGET, {
      ...APPS,
      [`GET ${MAIL}?environment=dev-a1`]: () => ({
        status: 200,
        body: {
          address: "dev-a1--acme--receipts@in.example.com",
          function: "receive",
          allow_from: []
        }
      })
    });
    await runMailAddress(fakeContext(), "acme/receipts", { appEnv: "dev-a1", json: false });
    expect(printed()).toBe("dev-a1--acme--receipts@in.example.com\n");
    expect(calls.at(-1)?.method).toBe("GET");
  });

  it("asks for production with no environment query, and says so when there is no address", async () => {
    stubFetch(TARGET, {
      ...APPS,
      [`GET ${MAIL}`]: () => ({
        status: 200,
        body: { address: null, function: "receive", allow_from: ["*@costco.com"] }
      })
    });
    await runMailAddress(fakeContext(), "acme/receipts", { json: false });
    expect(printed()).toBe("");
    expect(stderr.join("")).toContain("no mail address");
  });

  it("--json prints the server's answer as it is", async () => {
    const body = {
      address: "acme--receipts@in.example.com",
      function: "receive",
      allow_from: ["a@b.io"]
    };
    stubFetch(TARGET, { ...APPS, [`GET ${MAIL}`]: () => ({ status: 200, body }) });
    await runMailAddress(fakeContext(), "acme/receipts", { json: true });
    expect(JSON.parse(printed())).toEqual(body);
  });

  it("refuses a bad --app-env before any request, and a sandbox token outside its sandbox", async () => {
    const calls = stubFetch(TARGET, {});
    for (const run of [
      runMailAddress(fakeContext(), "acme/receipts", { appEnv: "nope!", json: false }),
      runMailAddress(fakeContext("oxy_sbx_abc"), "acme/receipts", {
        appEnv: "staging",
        json: false
      }),
      runMailAddress(fakeContext("oxy_sbx_abc"), "acme/receipts", { json: false })
    ]) {
      expect((await caught(run)).code).toBe(ExitCode.USAGE);
    }
    expect(calls).toEqual([]);
  });

  it("carries the server's 404 as exit 5", async () => {
    stubFetch(TARGET, { ...APPS });
    expect(
      (await caught(runMailAddress(fakeContext(), "acme/receipts", { json: false }))).code
    ).toBe(ExitCode.NOT_FOUND);
  });
});

describe("oxyc mail deliver", () => {
  const POST = `POST ${MAIL}?environment=dev-a1`;

  it("posts the file's raw bytes as message/rfc822 and reports the run", async () => {
    const text = "From: a@b.example\r\nSubject: caf\u00e9\r\n\r\nbody\r\n";
    const file = eml("a.eml", text);
    const calls = stubFetch(TARGET, {
      ...APPS,
      [POST]: () => ({ status: 200, body: { id: "m_1", outcome: "delivered", run_id: "r-9" } })
    });
    await runMailDeliver(fakeContext(), "acme/receipts", { file, appEnv: "dev-a1", json: false });
    const post = calls.find((c) => c.method === "POST");
    expect(post?.headers["content-type"]).toBe("message/rfc822");
    expect(Buffer.from(post?.bytes ?? []).toString("utf8")).toBe(text);
    expect(printed()).toBe("delivered, run r-9\n");
  });

  it("says held with its reason, and exits 0", async () => {
    stubFetch(TARGET, {
      ...APPS,
      [POST]: () => ({
        status: 200,
        body: { id: "m_1", outcome: "held", reason: "sender_not_allowed" }
      })
    });
    await runMailDeliver(fakeContext(), "acme/receipts", {
      file: eml(),
      appEnv: "dev-a1",
      json: false
    });
    expect(printed()).toBe("held: sender_not_allowed\n");
  });

  it("says why a message was dropped when the environment's held mail is full", async () => {
    stubFetch(TARGET, {
      ...APPS,
      [POST]: () => ({ status: 200, body: { id: "m_1", outcome: "dropped", reason: "held_full" } })
    });
    const e = await caught(
      runMailDeliver(fakeContext(), "acme/receipts", {
        file: eml(),
        appEnv: "dev-a1",
        json: false
      })
    );
    expect(printed()).toBe("dropped: held_full\n");
    expect(e.code).toBe(ExitCode.FAILURE);
    expect(e.message).toContain("held_full");
  });

  it("--json prints the server's answer", async () => {
    const body = { id: "m_1", outcome: "delivered", run_id: "r-9" };
    stubFetch(TARGET, { ...APPS, [POST]: () => ({ status: 200, body }) });
    await runMailDeliver(fakeContext(), "acme/receipts", {
      file: eml(),
      appEnv: "dev-a1",
      json: true
    });
    expect(JSON.parse(printed())).toEqual(body);
  });

  it("maps outcomes that are not a delivery onto the exit-code contract", async () => {
    const cases: [string, number][] = [
      ["no_such_address", ExitCode.NOT_FOUND],
      ["unreadable", ExitCode.REQUEST],
      ["paused", ExitCode.UNAVAILABLE],
      ["dropped", ExitCode.FAILURE]
    ];
    for (const [outcome, code] of cases) {
      stubFetch(TARGET, { ...APPS, [POST]: () => ({ status: 200, body: { id: "m_1", outcome } }) });
      const e = await caught(
        runMailDeliver(fakeContext(), "acme/receipts", {
          file: eml(),
          appEnv: "dev-a1",
          json: false
        })
      );
      expect(e.code, outcome).toBe(code);
      expect(e.message).toContain(outcome);
    }
  });

  it("refuses production, said or implied, before any request", async () => {
    const calls = stubFetch(TARGET, {});
    for (const appEnv of [undefined, "production"]) {
      const e = await caught(
        runMailDeliver(fakeContext(), "acme/receipts", { file: eml(), appEnv, json: false })
      );
      expect(e.code).toBe(ExitCode.USAGE);
      expect(e.message).toMatch(/production/);
      expect(`${e.message} ${e.hint}`).toMatch(/real address|test delivery/);
    }
    expect(calls).toEqual([]);
  });

  it("refuses a file over 30 MiB, and a missing file, before any request", async () => {
    const calls = stubFetch(TARGET, {});
    const big = join(dir, "big.eml");
    writeFileSync(big, "x");
    truncateSync(big, MAIL_MAX_BYTES + 1);
    const tooBig = await caught(
      runMailDeliver(fakeContext(), "acme/receipts", { file: big, appEnv: "dev-a1", json: false })
    );
    expect(tooBig.code).toBe(ExitCode.USAGE);
    expect(tooBig.message).toMatch(/30 MiB/);
    const missing = await caught(
      runMailDeliver(fakeContext(), "acme/receipts", {
        file: join(dir, "none.eml"),
        appEnv: "dev-a1",
        json: false
      })
    );
    expect(missing.code).toBe(ExitCode.USAGE);
    expect(calls).toEqual([]);
  });

  it("accepts a file of exactly 30 MiB", async () => {
    const edge = join(dir, "edge.eml");
    writeFileSync(edge, "x");
    truncateSync(edge, MAIL_MAX_BYTES);
    const calls = stubFetch(TARGET, {
      ...APPS,
      [POST]: () => ({ status: 200, body: { id: "m_1", outcome: "held", reason: "dmarc" } })
    });
    await runMailDeliver(fakeContext(), "acme/receipts", {
      file: edge,
      appEnv: "dev-a1",
      json: false
    });
    expect(calls.find((c) => c.method === "POST")?.bytes?.length).toBe(MAIL_MAX_BYTES);
  });

  it("carries a server refusal as exit 6", async () => {
    stubFetch(TARGET, {
      ...APPS,
      [POST]: () => ({
        status: 409,
        body: { error: "production_refused", message: "test delivery is refused for production" }
      })
    });
    const e = await caught(
      runMailDeliver(fakeContext(), "acme/receipts", { file: eml(), appEnv: "dev-a1", json: false })
    );
    expect(e.code).toBe(ExitCode.REQUEST);
  });
});

describe("oxyc mail held", () => {
  const HELD = `GET ${MAIL}/held?environment=dev-a1`;
  const ROWS = [
    {
      id: "m_2",
      from: "x@evil.example",
      from_name: null,
      subject: "Invoice",
      received_at: "2026-12-22T10:05:00Z",
      reason: "sender_not_allowed",
      size: 1200,
      attachment_count: 1,
      to: "acme--receipts@in.example.com",
      test: false
    },
    {
      id: "m_1",
      from: "y@b.io",
      from_name: "Y",
      subject: "Hello",
      received_at: "2026-12-22T10:00:00Z",
      reason: "dmarc",
      size: 800,
      attachment_count: 0,
      to: "acme--receipts@in.example.com",
      test: false
    }
  ];

  it("lists the held messages, one line each", async () => {
    stubFetch(TARGET, { ...APPS, [HELD]: () => ({ status: 200, body: ROWS }) });
    await runMailHeld(fakeContext(), "acme/receipts", { appEnv: "dev-a1", json: false });
    const lines = printed().trimEnd().split("\n");
    expect(lines).toHaveLength(2);
    expect(lines[0]).toContain("m_2");
    expect(lines[0]).toContain("x@evil.example");
    expect(lines[0]).toContain("sender_not_allowed");
    expect(lines[1]).toContain("dmarc");
  });

  it("says so when nothing is held, and --json prints the server's list", async () => {
    stubFetch(TARGET, { ...APPS, [HELD]: () => ({ status: 200, body: [] }) });
    await runMailHeld(fakeContext(), "acme/receipts", { appEnv: "dev-a1", json: false });
    expect(printed()).toBe("");
    expect(stderr.join("")).toContain("no held mail");
    stdout.length = 0;
    stubFetch(TARGET, { ...APPS, [HELD]: () => ({ status: 200, body: ROWS }) });
    await runMailHeld(fakeContext(), "acme/receipts", { appEnv: "dev-a1", json: true });
    expect(JSON.parse(printed())).toEqual(ROWS);
  });
});

describe("oxyc mail release", () => {
  const RELEASE = `POST ${MAIL}/held/m_1/release?environment=dev-a1`;

  it("releases one held message and reports the run", async () => {
    const calls = stubFetch(TARGET, {
      ...APPS,
      [RELEASE]: () => ({ status: 200, body: { id: "m_1", outcome: "delivered", run_id: "r-3" } })
    });
    await runMailRelease(fakeContext(), "acme/receipts", "m_1", { appEnv: "dev-a1", json: false });
    expect(printed()).toBe("delivered, run r-3\n");
    expect(calls.find((c) => c.method === "POST")?.body).toBeUndefined();
  });

  it("says held again when the release is held back, and --json prints the answer", async () => {
    const body = { id: "m_1", outcome: "held", reason: "storage_full" };
    stubFetch(TARGET, { ...APPS, [RELEASE]: () => ({ status: 200, body }) });
    await runMailRelease(fakeContext(), "acme/receipts", "m_1", { appEnv: "dev-a1", json: false });
    expect(printed()).toBe("held: storage_full\n");
    stdout.length = 0;
    await runMailRelease(fakeContext(), "acme/receipts", "m_1", { appEnv: "dev-a1", json: true });
    expect(JSON.parse(printed())).toEqual(body);
  });

  it("says held with the reason paused for mail that waited out a pause", async () => {
    stubFetch(TARGET, {
      ...APPS,
      [RELEASE]: () => ({ status: 200, body: { id: "m_1", outcome: "held", reason: "paused" } })
    });
    await runMailRelease(fakeContext(), "acme/receipts", "m_1", { appEnv: "dev-a1", json: false });
    expect(printed()).toBe("held: paused\n");
  });

  it("carries an unknown id as exit 5", async () => {
    stubFetch(TARGET, { ...APPS });
    const e = await caught(
      runMailRelease(fakeContext(), "acme/receipts", "m_1", { appEnv: "dev-a1", json: false })
    );
    expect(e.code).toBe(ExitCode.NOT_FOUND);
  });

  it("encodes the id as one path segment", async () => {
    const calls = stubFetch(TARGET, { ...APPS });
    await caught(
      runMailRelease(fakeContext(), "acme/receipts", "m_1/../x", { appEnv: "dev-a1", json: false })
    );
    expect(calls.at(-1)?.path).toContain("/held/m_1%2F..%2Fx/release");
  });
});

describe("oxyc mail discard", () => {
  const DISCARD = `DELETE ${MAIL}/held/m_1?environment=dev-a1`;

  it("needs --yes, and sends nothing without it", async () => {
    const calls = stubFetch(TARGET, {});
    const e = await caught(
      runMailDiscard(fakeContext(), "acme/receipts", "m_1", { appEnv: "dev-a1", json: false })
    );
    expect(e.code).toBe(ExitCode.USAGE);
    expect(e.message).toContain("--yes");
    expect(calls).toEqual([]);
  });

  it("discards the held message", async () => {
    const calls = stubFetch(TARGET, { ...APPS, [DISCARD]: () => ({ status: 204 }) });
    await runMailDiscard(fakeContext(), "acme/receipts", "m_1", {
      appEnv: "dev-a1",
      yes: true,
      json: false
    });
    expect(printed()).toBe("discarded m_1\n");
    expect(calls.some((c) => c.method === "DELETE")).toBe(true);
  });

  it("--json prints what happened", async () => {
    stubFetch(TARGET, { ...APPS, [DISCARD]: () => ({ status: 204 }) });
    await runMailDiscard(fakeContext(), "acme/receipts", "m_1", {
      appEnv: "dev-a1",
      yes: true,
      json: true
    });
    expect(JSON.parse(printed())).toEqual({ id: "m_1", discarded: true });
  });
});
