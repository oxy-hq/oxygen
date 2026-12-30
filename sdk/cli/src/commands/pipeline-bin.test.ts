/**
 * `oxyc pipeline reset`, driven through the real binary against a fake
 * deployment: the confirmation is settled by commander's `--yes` / `-y` and a
 * piped stdin, as a script or an agent runs it, and nothing is posted before
 * it is. `pipeline.test.ts` covers the verbs one function at a time.
 */

import { spawn } from "node:child_process";
import { existsSync, mkdtempSync, rmSync } from "node:fs";
import { createServer, type Server, type ServerResponse } from "node:http";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { afterAll, beforeAll, beforeEach, describe, expect, it } from "vitest";
import { ExitCode } from "../util/errors.js";

const BIN = resolve(dirname(fileURLToPath(import.meta.url)), "..", "..", "dist", "main.mjs");
const APP_ID = "a1a1a1a1-2222-3333-4444-555555555555";
const PIPELINES = `/api/customer-apps/${APP_ID}/environments/production/pipelines`;
const SCRATCH: string[] = [];

const STATUS = {
  name: "github",
  source: "pull-github",
  problem: null,
  running: false,
  liveRuns: [],
  lastRun: null,
  schedule: null,
  resources: [
    {
      name: "issues",
      disposition: "merge",
      cursor: { present: true, bytes: 22 },
      epoch: 0,
      version: 3,
      tables: ["issues"],
      updatedAt: "2026-12-30T08:00:00Z"
    }
  ]
};

let server: Server;
let base = "";
let requests: Array<{ method: string; url: string; body: string }> = [];

function json(res: ServerResponse, body: unknown, status = 200): void {
  res.writeHead(status, { "content-type": "application/json" });
  res.end(JSON.stringify(body));
}

beforeAll(async () => {
  server = createServer((req, res) => {
    let body = "";
    req.on("data", (d) => {
      body += d;
    });
    req.on("end", () => {
      const method = req.method ?? "GET";
      const url = req.url ?? "";
      requests.push({ method, url, body });
      if (method === "GET" && url.startsWith("/api/customer-apps?")) {
        return json(res, {
          items: [{ id: APP_ID, slug: "kept", org_slug: "acme" }],
          next_offset: null
        });
      }
      if (method === "GET" && url === `${PIPELINES}/github`) return json(res, STATUS);
      if (method === "POST" && url === `${PIPELINES}/github/reset`) {
        return json(
          res,
          { runId: "run-1", kind: "reset", pipeline: "github", environment: "production" },
          202
        );
      }
      res.writeHead(404);
      res.end("{}");
    });
  });
  await new Promise<void>((r) => server.listen(0, "127.0.0.1", r));
  base = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
});

afterAll(() => {
  server.close();
  for (const dir of SCRATCH) rmSync(dir, { recursive: true, force: true });
});

beforeEach(() => {
  requests = [];
});

/** Async, so the server above keeps answering while the binary runs. */
function oxyc(...args: string[]): Promise<{ status: number; stdout: string; stderr: string }> {
  if (!existsSync(BIN)) throw new Error(`${BIN} missing — run \`pnpm build\``);
  const home = mkdtempSync(join(tmpdir(), "oxyc-pipeline-"));
  SCRATCH.push(home);
  return new Promise((done) => {
    // stdin is a pipe, not a terminal: what reset without `--yes` refuses on.
    const child = spawn(process.execPath, [BIN, ...args, "--target", base], {
      env: {
        ...process.env,
        HOME: home,
        OXY_CREDENTIALS_PATH: join(home, "credentials.json"),
        OXYC_CACHE_DIR: join(home, "cache"),
        OXY_TOKEN: "test-token",
        OXYC_YES: "",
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

const posted = () => requests.filter((q) => q.method === "POST");

describe("oxyc pipeline reset, through the binary", () => {
  it("refuses with exit 8 and posts nothing with no terminal to ask", async () => {
    const r = await oxyc("pipeline", "reset", "acme/kept", "github");
    expect(r.status, r.stderr).toBe(ExitCode.REFUSED);
    expect(posted()).toEqual([]);
    expect(r.stderr).toContain("these tables are dropped with their rows: issues.");
    expect(r.stderr).toContain("pipeline reset needs --yes");
  });

  it("--yes and -y post the confirmation and print the queued run", async () => {
    for (const yes of ["--yes", "-y"]) {
      requests = [];
      const r = await oxyc("pipeline", "reset", "acme/kept", "github", yes);
      expect(r.status, r.stderr).toBe(0);
      expect(posted().map((q) => [q.url, JSON.parse(q.body)])).toEqual([
        [`${PIPELINES}/github/reset`, { confirm: "github" }]
      ]);
      expect(r.stdout).toBe("reset queued: run run-1\n");
    }
  });
});
