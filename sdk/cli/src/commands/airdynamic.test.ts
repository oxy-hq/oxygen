import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Context } from "../context/resolve.js";
import { CliError, ExitCode } from "../util/errors.js";

const client = vi.hoisted(() => ({ call: vi.fn(), send: vi.fn() }));
vi.mock("./experiments-client.js", async (orig) => ({
  ...(await orig<typeof import("./experiments-client.js")>()),
  call: client.call,
  send: client.send
}));

import {
  gateCell,
  readWorldFile,
  runAirdynamicBuilds,
  runAirdynamicPromote,
  runAirdynamicPublish
} from "./airdynamic.js";

let root: string;
const ctx = (cwd: string): Context =>
  ({ cwd, placeholders: () => ({ workspace: "ws-1" }) }) as unknown as Context;

beforeEach(() => {
  root = mkdtempSync(join(tmpdir(), "oxyc-airdynamic-test-"));
  client.call.mockReset();
  client.send.mockReset();
});
afterEach(() => rmSync(root, { recursive: true, force: true }));

describe("readWorldFile", () => {
  it("refuses an exact world before any request", async () => {
    const path = join(root, "w.dynamic.yml");
    writeFileSync(path, "name: w\nobserve: exact\n");
    expect(() => readWorldFile(path)).toThrow(/no module to publish/);
    await expect(runAirdynamicPublish(ctx(root), path, {})).rejects.toMatchObject({
      code: ExitCode.USAGE
    });
    expect(client.call).not.toHaveBeenCalled();
  });

  it("refuses a file without a module", () => {
    const path = join(root, "w.dynamic.yml");
    writeFileSync(path, "name: w\n");
    expect(() => readWorldFile(path)).toThrow(/no `module:`/);
  });
});

describe("publish", () => {
  it("bundles the module relative to the file and posts the build", async () => {
    const text = "name: forecast\nmodule: m/forecast.world.ts\n";
    const path = join(root, "forecast.dynamic.yml");
    writeFileSync(path, text);
    const run = vi.fn((_l: string, _c: string, args: string[]) => {
      const outfile = args.find((a) => a.startsWith("--outfile="))?.slice("--outfile=".length);
      writeFileSync(outfile as string, "export default 1;");
    });
    client.call.mockResolvedValue({
      build: "b1",
      schema_hash: "a".repeat(64),
      matches_compiled: true
    });
    await runAirdynamicPublish(ctx(root), path, { json: true, run });
    const [label, command, args, cwd] = run.mock.calls[0] as unknown as [
      string,
      string,
      string[],
      string
    ];
    expect(label).toBe(`airdynamic:${join(root, "m/forecast.world.ts")}`);
    expect(command).toBe("pnpm");
    expect(args[2]).toBe(join(root, "m/forecast.world.ts"));
    expect(args.some((a) => a.endsWith("world.js"))).toBe(true);
    expect(cwd).toBe(root);
    const [, method, url, body] = client.call.mock.calls[0] ?? [];
    expect(method).toBe("POST");
    expect(url).toBe("/api/ws-1/airdynamic/worlds/forecast/builds");
    expect(body).toMatchObject({ v: 1, world_file: text, module: "export default 1;" });
    expect(Object.keys(body)).toContain("commit_sha");
  });
});

describe("publish output", () => {
  it("says to push, wait for the compile and publish again when the file is not compiled", async () => {
    const path = join(root, "forecast.dynamic.yml");
    writeFileSync(path, "name: forecast\nmodule: forecast.world.ts\n");
    const run = vi.fn((_l: string, _c: string, args: string[]) => {
      const outfile = args.find((a) => a.startsWith("--outfile="))?.slice("--outfile=".length);
      writeFileSync(outfile as string, "export default 1;");
    });
    client.call.mockResolvedValue({
      build: "b1",
      schema_hash: "a".repeat(32),
      matches_compiled: false
    });
    const err = vi.spyOn(process.stderr, "write").mockImplementation(() => true);
    const out = vi.spyOn(process.stdout, "write").mockImplementation(() => true);
    let printed = "";
    try {
      await runAirdynamicPublish(ctx(root), path, { run });
      printed = [...err.mock.calls, ...out.mock.calls].map((c) => String(c[0])).join("");
    } finally {
      err.mockRestore();
      out.mockRestore();
    }
    expect(printed).toContain("matches_compiled: false");
    expect(printed).toContain("push the file, wait for its compile, then publish again");
    expect(printed).not.toContain("push it and wait");
  });
});

describe("promote", () => {
  it("exits 6 with the gate's failures on 409", async () => {
    client.send.mockResolvedValue({
      status: 409,
      body: JSON.stringify({
        error: "build_not_served",
        message: "build has not passed its gate",
        gate: {
          passed: false,
          at: 1,
          steps: [0, 3],
          rows: 9,
          failures: [{ export: "forecast", why: "threw" }]
        }
      })
    });
    const err = await runAirdynamicPromote(ctx(root), "forecast", {}).catch((e) => e);
    expect(err).toBeInstanceOf(CliError);
    expect(err.code).toBe(ExitCode.REQUEST);
    expect(err.detail).toContain("forecast: threw");
    expect(err.serverCode).toBe("build_not_served");
    expect(err.remedy).toContain("oxyc airdynamic builds forecast");
  });

  it("exits 6 with the server's hint on build_mismatch", async () => {
    client.send.mockResolvedValue({
      status: 409,
      body: JSON.stringify({
        error: "build_mismatch",
        code: "build_mismatch",
        message: "this build was made for another version of the world file",
        hint: "publish again; `oxyc airdynamic builds forecast` lists the builds"
      })
    });
    const err = await runAirdynamicPromote(ctx(root), "forecast", {}).catch((e) => e);
    expect(err).toBeInstanceOf(CliError);
    expect(err.code).toBe(ExitCode.REQUEST);
    expect(err.serverCode).toBe("build_mismatch");
    expect(err.message).toContain("another version of the world file");
    expect(err.remedy).toContain("oxyc airdynamic builds forecast");
    expect(err.detail).toBeUndefined();
  });

  it("refuses a 200 without a build", async () => {
    client.send.mockResolvedValue({ status: 200, body: "" });
    const err = await runAirdynamicPromote(ctx(root), "forecast", {}).catch((e) => e);
    expect(err).toBeInstanceOf(CliError);
  });

  it("sends the named build", async () => {
    client.send.mockResolvedValue({
      status: 200,
      body: JSON.stringify({ build: "b2", environment: "production" })
    });
    await runAirdynamicPromote(ctx(root), "forecast", { build: "b2", json: true });
    expect((client.send.mock.calls[0] ?? []).slice(1)).toEqual([
      "POST",
      "/api/ws-1/airdynamic/worlds/forecast/promote",
      { v: 1, build: "b2" }
    ]);
  });
});

describe("builds", () => {
  it("renders pending, passed and failed gates", async () => {
    expect(gateCell(null)).toBe("pending");
    const g = { passed: true, at: 1, steps: [0, 1] as [number, number], rows: 1, failures: [] };
    expect(gateCell(g)).toBe("passed");
    expect(gateCell({ ...g, passed: false, failures: [{ export: "a", why: "b" }] })).toBe(
      "failed: 1"
    );
    client.call.mockResolvedValue([
      { build: "b1", created_at: "2026-12-22T00:00:00Z", gate: null, environments: ["staging"] }
    ]);
    const write = vi.spyOn(process.stdout, "write").mockImplementation(() => true);
    await runAirdynamicBuilds(ctx(root), "forecast", {});
    const out = write.mock.calls.map((c) => c[0]).join("");
    write.mockRestore();
    expect(out).toMatch(/b1\s+2026-12-22T00:00:00Z\s+pending\s+staging/);
  });
});
