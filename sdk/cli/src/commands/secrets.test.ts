/**
 * `oxyc secrets copy`, driven through the real binary against a fake deployment.
 *
 * A LOCAL SERVER, not a mock, for the reason `assume.test.ts` gives: what is under
 * test is the wire contract with `POST /api/admin/secrets/copy` (the body it sends,
 * how an org slug becomes a workspace id, what each status becomes) and the one
 * property that makes the command worth having: it never takes, reads or prints a
 * value.
 */

import { spawn } from "node:child_process";
import { existsSync, mkdtempSync, rmSync } from "node:fs";
import { createServer, type Server } from "node:http";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { afterAll, beforeAll, beforeEach, describe, expect, it } from "vitest";
import { ExitCode } from "../util/errors.js";

const BIN = resolve(dirname(fileURLToPath(import.meta.url)), "..", "..", "dist", "main.mjs");
const SCRATCH: string[] = [];
afterAll(() => {
  for (const dir of SCRATCH) rmSync(dir, { recursive: true, force: true });
});

const ORG_A = "aaaaaaaa-0000-4000-8000-00000000000a";
const ORG_B = "bbbbbbbb-0000-4000-8000-00000000000b";
const ORG_TWO = "cccccccc-0000-4000-8000-00000000000c";
const ORG_NONE = "dddddddd-0000-4000-8000-00000000000d";
const WS_A = "11111111-0000-4000-8000-00000000000a";
const WS_B = "22222222-0000-4000-8000-00000000000b";
const WS_UUID = "33333333-0000-4000-8000-00000000003c";

const SERVER_VALUE_THAT_MUST_NOT_APPEAR = "sk-live-never-printed";

let server: Server;
let base: string;
/** Every request the fake deployment received, in order. */
let seen: { method: string; url: string; body: string }[];
let copyStatus = 200;
let copyBody: unknown;

const OK = { id: "99999999-0000-4000-8000-000000000099", name: "ANTHROPIC_API_KEY" };

/** What the fake deployment answers for a request: a status and a JSON body. */
function answer(method: string, url: string): [number, unknown] {
  if (url === "/api/orgs") {
    return [
      200,
      [
        { slug: "acme", id: ORG_A },
        { slug: "globex", id: ORG_B },
        { slug: "twins", id: ORG_TWO },
        { slug: "empty", id: ORG_NONE }
      ]
    ];
  }
  if (url.startsWith("/api/admin/workspaces-meta")) {
    const rows: Record<string, unknown> = {
      [ORG_A]: [{ id: WS_A }],
      [ORG_B]: { items: [{ id: WS_B }] },
      [ORG_TWO]: [{ id: WS_A }, { id: WS_B }]
    };
    return [200, rows[new URL(url, "http://x").searchParams.get("org_id") ?? ""] ?? []];
  }
  if (url === "/api/admin/secrets/copy" && method === "POST") return [copyStatus, copyBody];
  return [404, {}];
}

beforeAll(async () => {
  server = createServer((req, res) => {
    let body = "";
    req.on("data", (c) => {
      body += c;
    });
    req.on("end", () => {
      const url = req.url ?? "";
      seen.push({ method: req.method ?? "", url, body });
      const [status, payload] = answer(req.method ?? "", url);
      res.writeHead(status, { "content-type": "application/json" });
      res.end(JSON.stringify(payload));
    });
  });
  await new Promise<void>((r) => server.listen(0, "127.0.0.1", r));
  base = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
});
afterAll(() => server.close());

beforeEach(() => {
  seen = [];
  copyStatus = 200;
  copyBody = { ...OK, workspace_id: WS_B, outcome: "created" };
});

/** ASYNC: `spawnSync` would block the loop the fake server lives on (see `assume.test.ts`). */
function oxyc(...args: string[]): Promise<{ status: number; stdout: string; stderr: string }> {
  if (!existsSync(BIN)) throw new Error(`${BIN} missing — run \`pnpm build\``);
  const home = mkdtempSync(join(tmpdir(), "oxyc-secrets-"));
  SCRATCH.push(home);
  return new Promise((done) => {
    const child = spawn(process.execPath, [BIN, ...args, "--target", base], {
      env: {
        ...process.env,
        HOME: home,
        OXY_CREDENTIALS_PATH: join(home, "credentials.json"),
        OXYC_CACHE_DIR: join(home, "cache"),
        OXY_TOKEN: "test-token",
        NO_COLOR: "1"
      }
    });
    let stdout = "";
    let stderr = "";
    child.stdout.on("data", (d) => {
      stdout += d;
    });
    child.stderr.on("data", (d) => {
      stderr += d;
    });
    child.on("close", (status) => done({ status: status ?? -1, stdout, stderr }));
  });
}

const copy = (...extra: string[]) =>
  oxyc(
    "secrets",
    "copy",
    "ANTHROPIC_API_KEY",
    "--from",
    "acme",
    "--to",
    "globex",
    "-r",
    "staging setup",
    ...extra
  );

const posted = () => seen.filter((r) => r.url === "/api/admin/secrets/copy");

describe("oxyc secrets copy: the request", () => {
  it("resolves each org to its workspace and posts exactly the five fields", async () => {
    const r = await copy();
    expect(r.status).toBe(ExitCode.OK);
    expect(posted()).toHaveLength(1);
    expect(JSON.parse(posted()[0]?.body ?? "{}")).toEqual({
      from_workspace_id: WS_A,
      to_workspace_id: WS_B,
      name: "ANTHROPIC_API_KEY",
      reason: "staging setup",
      overwrite: false
    });
  });

  it("sends overwrite only when asked", async () => {
    await copy("--overwrite");
    expect(JSON.parse(posted()[0]?.body ?? "{}").overwrite).toBe(true);
  });

  it("takes a workspace UUID as it is, with no lookup", async () => {
    const r = await oxyc("secrets", "copy", "KEY", "--from", WS_UUID, "--to", WS_B, "-r", "why");
    expect(r.status).toBe(ExitCode.OK);
    expect(seen.map((s) => s.url)).toEqual(["/api/admin/secrets/copy"]);
    const sent = JSON.parse(posted()[0]?.body ?? "{}");
    expect(sent.from_workspace_id).toBe(WS_UUID);
    expect(sent.to_workspace_id).toBe(WS_B);
  });

  it("makes no request when an argument is missing or blank", async () => {
    for (const args of [
      ["secrets", "copy", "KEY", "--to", "globex", "-r", "why"],
      ["secrets", "copy", "KEY", "--from", "acme", "-r", "why"],
      ["secrets", "copy", "KEY", "--from", "acme", "--to", "globex"],
      ["secrets", "copy", "KEY", "--from", "acme", "--to", "globex", "-r", "   "]
    ]) {
      const r = await oxyc(...args);
      expect(r.status, args.join(" ")).toBe(ExitCode.USAGE);
    }
    expect(seen).toEqual([]);
  });

  it("has no flag that takes a value", async () => {
    for (const flag of ["--value", "--from-value", "--stdin", "--file"]) {
      const r = await copy(flag, "x");
      expect(r.status, flag).toBe(ExitCode.USAGE);
    }
    expect(posted()).toEqual([]);
  });

  it("asks for a workspace UUID when an org has several, and says so when it has none", async () => {
    const several = await oxyc(
      "secrets",
      "copy",
      "KEY",
      "--from",
      "twins",
      "--to",
      "globex",
      "-r",
      "why"
    );
    expect(several.status).toBe(ExitCode.USAGE);
    expect(several.stderr).toContain(WS_A);
    const none = await oxyc(
      "secrets",
      "copy",
      "KEY",
      "--from",
      "acme",
      "--to",
      "empty",
      "-r",
      "why"
    );
    expect(none.status).toBe(ExitCode.NOT_FOUND);
    expect(posted()).toEqual([]);
  });
});

describe("oxyc secrets copy: the output", () => {
  it("names the secret and the destination, and nothing else", async () => {
    const r = await copy();
    expect(r.stdout.trim()).toBe(`Copied ANTHROPIC_API_KEY in workspace ${WS_B}.`);
    expect(r.stderr).not.toContain(SERVER_VALUE_THAT_MUST_NOT_APPEAR);
  });

  it("says replaced when the destination's value was replaced", async () => {
    copyBody = { ...OK, workspace_id: WS_B, outcome: "replaced" };
    const r = await copy("--overwrite");
    expect(r.stdout.trim()).toBe(`Replaced ANTHROPIC_API_KEY in workspace ${WS_B}.`);
  });

  it("--json is the server's response: id, name, workspace_id, outcome", async () => {
    const r = await copy("--json");
    expect(JSON.parse(r.stdout)).toEqual({ ...OK, workspace_id: WS_B, outcome: "created" });
  });
});

describe("oxyc secrets copy: the exit codes", () => {
  it.each([
    [404, { error: "Secret 'X' not found in the source workspace" }, ExitCode.NOT_FOUND],
    // 8: the copy would have overwritten the destination's value, which is what REFUSED means.
    [409, { error: "already exists" }, ExitCode.REFUSED],
    [403, { error: "Forbidden" }, ExitCode.AUTH],
    [401, {}, ExitCode.AUTH],
    [400, { error: "A reason is required" }, ExitCode.REQUEST],
    [422, { error: "App-scoped secrets cannot be copied" }, ExitCode.REQUEST],
    [500, { error: "Failed to copy secret" }, ExitCode.UNAVAILABLE]
  ])("%i is exit %i", async (status, body, code) => {
    copyStatus = status;
    copyBody = body;
    const r = await copy();
    expect(r.status).toBe(code);
    expect(r.stdout).toBe("");
  });

  it("a 409 tells the caller about --overwrite; a 403 about a live assume session", async () => {
    copyStatus = 409;
    copyBody = { error: "exists" };
    expect((await copy()).stderr).toContain("--overwrite");
    copyStatus = 403;
    copyBody = { error: "Forbidden" };
    expect((await copy()).stderr).toContain("oxyc assume end");
  });
});
