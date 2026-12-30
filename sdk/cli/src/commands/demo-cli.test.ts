import { readFileSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { join } from "node:path";
import { Command } from "commander";
import { afterEach, beforeEach, describe, expect, it, onTestFinished, vi } from "vitest";
import { copyOfShop, withBundler } from "../testing/corner-shop.js";
import { BUSY_MACHINE } from "../testing/own-app.js";
import { ExitCode } from "../util/errors.js";
import { registerDemo } from "./demo-cli.js";

vi.setConfig(BUSY_MACHINE);

/** What the command wrote, results and the rest. */
let said = "";
let beside = "";

beforeEach(() => {
  process.env.NO_COLOR = "1";
  [said, beside] = ["", ""];
  vi.spyOn(process.stdout, "write").mockImplementation((text) => {
    said += String(text);
    return true;
  });
  vi.spyOn(process.stderr, "write").mockImplementation((text) => {
    beside += String(text);
    return true;
  });
});

afterEach(() => {
  // Ends what a case that failed left open.
  process.emit("SIGHUP");
  vi.restoreAllMocks();
});

const demo = (...args: string[]): Promise<unknown> => {
  const program = new Command().exitOverride();
  registerDemo(program);
  return program.parseAsync(["demo", "--no-open", ...args], { from: "user" });
};

/** The command with an app open: its address, a way to ask it something, and the end of it. */
async function opened(...args: string[]) {
  const running = demo(...args);
  const url = await vi.waitUntil(() => /http:\S+/.exec(said)?.[0], {
    timeout: BUSY_MACHINE.testTimeout / 2
  });
  const post = async (path: string, body: object): Promise<string> => {
    const headers = { "content-type": "application/json" };
    const init = { method: "POST", headers, body: JSON.stringify(body) };
    return (await fetch(new URL(path, url), init)).text();
  };
  const end = async (): Promise<void> => {
    process.emit("SIGHUP");
    await running;
  };
  return { url, post, end };
}

const QUESTIONS = "/api/projects/00000000-0000-4000-8000-000000000003/semantic-query";

/** A function that wants something of another host, and logs a lot before it does. */
const ASKS_ELSEWHERE = `export default async (_req: unknown, ctx: any) => {
  for (let shelf = 1; shelf < 9; shelf += 1) ctx.log("shelf", shelf);
  await ctx.fetch("https://prices.example/today");
  return Response.json({});
};`;

/** A function that a page asks where to put a photo, and what became of it. */
const HANDS_OUT_ADDRESSES = `export default async (req: { body: string }, ctx: any) => {
  const { key: known } = JSON.parse(req.body);
  if (known) {
    return Response.json({ kept: await ctx.storage.get(known, { encoding: "base64" }) });
  }
  const { url, key } = await ctx.storage.getUploadUrl({ pathname: "photos/a shelf.jpg" });
  const { url: get } = await ctx.storage.getDownloadUrl(key);
  return Response.json({ put: url, get, key });
};`;

describe("oxyc demo", () => {
  it.each([
    [["--port", "80a"], "`80a` is not a port"],
    [["--today", "2026-02-30"], "`2026-02-30` is not a day"],
    [["--shots", "pictures", "--press"], "--shots and --press are two runs"],
    [["--shots", "package.json"], "`package.json` is a file"],
    [["--json"], "--json goes with --press"],
    [["--app-dir", "/nowhere"], "no oxy-app.json in /nowhere"],
    [["--app-dir", copyOfShop(), "--no-build"], "Order plan has no built pages in "]
  ])("%j is a mistake in the command", async (args, message) => {
    await expect(demo(...args)).rejects.toMatchObject({
      message: expect.stringContaining(message),
      code: ExitCode.USAGE
    });
  });

  it("opens the app on data that answers and on the day it is told, until it is ended", async () => {
    const { url, post, end } = await opened("--app-dir", copyOfShop(), "--today", "2026-12-08");
    expect(said).toBe(`Order plan is open on made-up data   ${url}\n`);
    expect(beside).toContain("\n  data model views: 4, functions that run here: 0 of 2,");
    expect(beside).toMatch(/could not be made up: its functions do not run: .*"esbuild" not found/);
    const page = await (await fetch(url)).text();
    // Both come before anything of the app's own.
    expect(page.indexOf("Content-Security-Policy")).toBeLessThan(page.indexOf("Made-up data"));
    expect(page.indexOf("Made-up data")).toBeLessThan(page.indexOf("main.js"));
    expect(page).toContain(String(Date.UTC(2026, 11, 8, 12)));
    const names = { topic: "order_plan", dimensions: ["suppliers.supplier_name"], limit: 3 };
    expect(JSON.parse(await post(QUESTIONS, names)).rows).toHaveLength(3);
    await end();
    await expect(fetch(url)).rejects.toThrow();
  });

  it("runs the app's functions, and tells of every call that goes wrong", async () => {
    const dir = withBundler(copyOfShop());
    writeFileSync(join(dir, "functions", "list-notes.ts"), ASKS_ELSEWHERE);
    const { url, post, end } = await opened("--app-dir", dir);
    expect(beside).toContain("functions that run here: 2 of 2, own tables filled: 1 of 1\n");
    expect(beside).toContain("\n  only what the app asks for is made up: ");
    beside = "";
    await post(QUESTIONS, { topic: "order_plan", dimensions: ["suppliers.colour"] });
    expect(await post("fn/save-note", { text: "Order more" })).toContain('{"saved":true}');
    await post("fn/save-note", {});
    await post("fn/save-note", {});
    await post("fn/list-notes", {});
    expect(await (await fetch(new URL("/api/work", url))).json()).toEqual([]);
    await fetch(new URL("/api/weather", url));
    expect(beside.trimEnd().split("\n")).toEqual([
      expect.stringMatching(/^ {2}✗ the data model, asked for suppliers\.colour, answered 400: ./),
      "  · save-note answered 400: Write something first.",
      "  · save-note answered 400, as before",
      ...[1, 2, 3, 4, 5].map((shelf) => `  list-notes: shelf ${shelf}`),
      "  · list-notes needs prices.example, which it did not get",
      "  · GET /api/weather: nothing on this machine answers that"
    ]);
    await end();
  });

  it("takes in a file that a page adds, for the app's functions and for a page", async () => {
    const dir = withBundler(copyOfShop());
    const manifest = JSON.parse(readFileSync(join(dir, "oxy-app.json"), "utf8"));
    manifest.functions["list-notes"].storage = { read: true, write: true };
    writeFileSync(join(dir, "oxy-app.json"), JSON.stringify(manifest));
    writeFileSync(join(dir, "functions", "list-notes.ts"), HANDS_OUT_ADDRESSES);
    const { post, end } = await opened("--app-dir", dir);
    const ask = async (body: object) => {
      const [, answer = ""] = /data: (.*)/.exec(await post("fn/list-notes", body)) ?? [];
      return JSON.parse(answer);
    };
    const { put, get, key } = await ask({});
    expect((await fetch(get)).status).toBe(404);
    const photo = Buffer.from([0xff, 0xd8, 0, 0x80]);
    const headers = { "content-type": "image/jpeg" };
    expect((await fetch(put, { method: "PUT", headers, body: photo })).status).toBe(200);
    const shown = await fetch(get);
    expect(shown.headers.get("content-type")).toBe("image/jpeg");
    expect(Buffer.from(await shown.arrayBuffer())).toEqual(photo);
    expect((await ask({ key })).kept).toMatchObject({ body: photo.toString("base64"), size: 4 });
    await end();
  });

  it("says so when the port it is told to use is taken", async () => {
    const other = createServer();
    onTestFinished(() => void other.close());
    await new Promise<void>((ready) => other.listen(0, "127.0.0.1", ready));
    const { port } = other.address() as AddressInfo;
    await expect(demo("--app-dir", copyOfShop(), "--port", String(port))).rejects.toMatchObject({
      message: `port ${port} is taken`,
      code: ExitCode.USAGE
    });
  });
});
