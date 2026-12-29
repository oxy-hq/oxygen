/**
 * `oxyc sdk upgrade`: which apps it takes on, what it prints, how it exits.
 * The steps themselves are in `../sdk-upgrade/sdk-upgrade.test.ts`.
 */

import { spawnSync } from "node:child_process";
import {
  chmodSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Context } from "../context/resolve.js";
import { FakeChromium } from "../testing/fake-playwright.js";
import { ExitCode } from "../util/errors.js";
import { runSdkUpgrade, type SdkUpgradeFlags } from "./sdk-upgrade.js";

const TARGET = "https://oxy.test";
let dir: string;
let calls: string[];
let stdout: string[];

function git(cwd: string, ...args: string[]): string {
  const identity = [
    "-c",
    "user.name=T",
    "-c",
    "user.email=t@oxy.test",
    "-c",
    "commit.gpgsign=false"
  ];
  const result = spawnSync("git", [...identity, ...args], { cwd, encoding: "utf8" });
  if (result.status !== 0) throw new Error(result.stderr);
  return result.stdout.trim();
}

/** The clone the command would have made, already in place, so nothing reaches GitHub. */
function cloneOf(repo: string, apps: Record<string, string>, build = "true"): string {
  const root = join(dir, "repos", repo.replace("/", "__"));
  mkdirSync(root, { recursive: true });
  git(root, "init", "--quiet", "--initial-branch=main");
  writeFileSync(join(root, "pnpm-workspace.yaml"), "");
  writeFileSync(join(root, ".gitignore"), "node_modules\n");
  for (const [slug, test] of Object.entries(apps)) {
    mkdirSync(join(root, slug));
    writeFileSync(
      join(root, slug, "oxy-app.json"),
      JSON.stringify({ slug, orgSlug: "acme", build: { command: build } })
    );
    writeFileSync(
      join(root, slug, "package.json"),
      JSON.stringify({ scripts: { test }, dependencies: { "@oxy-hq/sdk": "^2.36.0" } })
    );
  }
  git(root, "add", "--all");
  git(root, "commit", "--quiet", "--message", "apps");
  return git(root, "rev-parse", "HEAD");
}

interface Live {
  id: string;
  sha?: string;
  repo?: string;
  published?: boolean;
}

function serve(apps: Record<string, Live>): void {
  const items = Object.entries(apps).map(([label, { id, published }]) => {
    const [org_slug, slug] = label.split("/");
    return {
      id,
      org_slug,
      slug,
      published_at: published === false ? null : "2026-12-01T00:00:00Z"
    };
  });
  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: string | URL, init?: RequestInit) => {
      const path = String(input).replace(TARGET, "");
      calls.push(`${init?.method ?? "GET"} ${path}`);
      if (path.endsWith("/9.9.9")) return new Response("{}", { status: 404 });
      const app = Object.values(apps).find(({ id }) => path.includes(`/${id}/builds`));
      const build = {
        build_id: "b",
        is_published: true,
        created_at: "2026-12-01T00:00:00Z",
        source_repo: app?.repo ?? null,
        commit_sha: app?.sha ?? null
      };
      return new Response(JSON.stringify(app ? { builds: [build] } : { items, next_offset: null }));
    })
  );
}

const ctx = () =>
  ({
    cwd: dir,
    flags: {},
    target: () => TARGET,
    storedBearer: () => "tok",
    apiKey: () => undefined,
    customer: () => undefined
  }) as unknown as Context;

const upgrade = (
  asked: string[],
  flags: Partial<SdkUpgradeFlags> = {},
  version = "2.39.0",
  load?: () => Promise<FakeChromium>
) =>
  runSdkUpgrade(
    ctx(),
    version,
    asked,
    {
      skip: [],
      dir,
      open: false,
      dryRun: false,
      json: true,
      ...flags
    },
    load
  );

const printed = () => JSON.parse(stdout.join(""));

beforeEach(() => {
  dir = mkdtempSync(join(tmpdir(), "oxyc-sdk-cmd-"));
  calls = [];
  stdout = [];
  vi.spyOn(process.stdout, "write").mockImplementation((chunk) => stdout.push(String(chunk)) > 0);
  vi.spyOn(process.stderr, "write").mockImplementation(() => true);
  mkdirSync(join(dir, "bin"));
  // Installs what package.json declares; `run test` runs the script itself.
  writeFileSync(
    join(dir, "bin/pnpm"),
    `#!/bin/sh
if [ "$1" = install ]; then
  for d in */; do
    v=$(sed -n 's/.*sdk":"[\\^]*\\([0-9.]*\\)".*/\\1/p' "$d/package.json" 2>/dev/null)
    mkdir -p "$d/node_modules/@oxy-hq/sdk"; echo "{\\"version\\":\\"$v\\"}" > "$d/node_modules/@oxy-hq/sdk/package.json"
  done
elif [ "$2" = test ]; then sh -c "$(sed -n 's/.*"test":"\\([^"]*\\)".*/\\1/p' package.json)"; fi
`
  );
  chmodSync(join(dir, "bin/pnpm"), 0o755);
  vi.stubEnv("PATH", `${join(dir, "bin")}:${process.env.PATH}`);
});
afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  vi.unstubAllEnvs();
  rmSync(dir, { recursive: true, force: true });
});

const REPO = "oxy-hq/shop";

// Real git and real processes: a busy machine takes several times as long.
describe("oxyc sdk upgrade", { timeout: 30_000 }, () => {
  it("refuses a version it cannot pin, before any request", async () => {
    serve({});
    await expect(upgrade([], {}, "latest")).rejects.toMatchObject({ code: ExitCode.USAGE });
    await expect(upgrade([], { jobs: "0" })).rejects.toMatchObject({ code: ExitCode.USAGE });
    expect(calls).toEqual([]);
  });

  it("refuses a version npm does not have, before asking the deployment", async () => {
    serve({ "acme/store": { id: "1" } });
    await expect(upgrade([], {}, "9.9.9")).rejects.toMatchObject({ code: ExitCode.USAGE });
    expect(calls).toEqual(["GET https://registry.npmjs.org/@oxy-hq%2fsdk/9.9.9"]);
  });

  it("does not work inside a pnpm workspace, which every install would reach", async () => {
    serve({ "acme/store": { id: "1" } });
    writeFileSync(join(dir, "pnpm-workspace.yaml"), "");
    const inside = upgrade([], { dir: join(dir, "work") });
    await expect(inside).rejects.toMatchObject({
      code: ExitCode.USAGE,
      message: expect.stringContaining(`inside the pnpm workspace ${dir}`)
    });
    expect(calls).toEqual([]);
    expect(existsSync(join(dir, "work"))).toBe(false);
  });

  it("says when a step passed only the second time", async () => {
    const slow =
      "grep -q 2.36 node_modules/@oxy-hq/sdk/* || [ -e tried ] || { touch tried; exit 1; }";
    const sha = cloneOf(REPO, { store: slow });
    serve({ "acme/store": { id: "1", sha, repo: REPO } });
    await upgrade([], { json: false });
    expect(stdout.join("")).toContain("test passed only when it was run again");
  });

  it("does not take a mistyped --org for one with nothing to do", async () => {
    serve({ "acme/store": { id: "1" } });
    const none = upgrade([], { org: "acmee" });
    await expect(none).rejects.toMatchObject({ code: ExitCode.NOT_FOUND });
    const other = upgrade(["acme/store"], { org: "globex" });
    await expect(other).rejects.toMatchObject({
      code: ExitCode.USAGE,
      message: "acme/store: not in --org globex"
    });
  });

  it("reports which commit was tested, and that GitHub could not be asked for a newer one", async () => {
    const sha = cloneOf(REPO, { store: "true" });
    serve({ "acme/store": { id: "1", sha, repo: REPO } });
    await upgrade([]);
    const path = join(dir, "repos/oxy-hq__shop");
    expect(printed().clones).toEqual([{ repo: REPO, path, commit: sha, commits_behind: null }]);
    expect(vi.mocked(process.stderr.write).mock.calls.join("")).toContain("could not ask GitHub");
  });

  it("prints the errors the upgrade added to a step that failed already", async () => {
    const added = "echo Error: old; grep -q 2.36 node_modules/@oxy-hq/sdk/* || echo Error: new";
    const sha = cloneOf(REPO, { store: `${added}; exit 1` });
    serve({ "acme/store": { id: "1", sha, repo: REPO } });
    await expect(upgrade([], { json: false })).rejects.toMatchObject({
      code: ExitCode.CHECK_FAILED
    });
    const text = stdout.join("");
    expect(text).toContain("test failed, with errors it did not have before");
    expect(text).toContain(
      "test: failed; without the upgrade: fails too, but without these errors\n    Error: new\n"
    );
  });

  it("stops on an app that does not exist, in the list or in --skip", async () => {
    serve({ "acme/store": { id: "1" } });
    await expect(upgrade(["acme/stroe"])).rejects.toMatchObject({ code: ExitCode.NOT_FOUND });
    await expect(upgrade([], { skip: ["acme/stroe"] })).rejects.toMatchObject({
      code: ExitCode.NOT_FOUND
    });
  });

  it("with no app named takes every live one, minus --skip, and only reads the server", async () => {
    const sha = cloneOf(REPO, { store: "true", orders: "true" });
    serve({
      "acme/store": { id: "1", sha, repo: REPO },
      "acme/orders": { id: "2", sha, repo: REPO },
      "acme/lost": { id: "3" },
      "acme/draft": { id: "4", published: false },
      "globex/store": { id: "5", sha, repo: REPO }
    });
    await upgrade([], { skip: ["acme/orders"], org: "acme", dryRun: true });
    const plan = printed();
    expect(plan.would_upgrade).toMatchObject([{ apps: ["acme/store"], from: "^2.36.0" }]);
    expect(plan.skipped).toMatchObject([
      { app: "acme/lost", reason: "source_unrecorded" },
      { app: "acme/orders", reason: "asked_to_skip" }
    ]);
    expect(calls.every((call) => call.startsWith("GET "))).toBe(true);
    // A dry run edits nothing.
    const file = join(dir, "repos/oxy-hq__shop/store/package.json");
    expect(readFileSync(file, "utf8")).toContain("^2.36.0");
    expect(existsSync(join(dir, "report.json"))).toBe(false);
  });

  it("exits 9 when an app is not ready, with the whole report written", async () => {
    const sha = cloneOf(REPO, { store: "true", orders: "grep -q 2.36 node_modules/@oxy-hq/sdk/*" });
    serve({
      "acme/store": { id: "1", sha, repo: REPO },
      "acme/orders": { id: "2", sha, repo: REPO }
    });
    await expect(upgrade([])).rejects.toMatchObject({ code: ExitCode.CHECK_FAILED });
    expect(
      printed().upgraded.map((r: { apps: string[]; status: string }) => [r.apps[0], r.status])
    ).toEqual([
      ["acme/orders", "broken_by_upgrade"],
      ["acme/store", "ready"]
    ]);
    expect(JSON.parse(readFileSync(join(dir, "report.json"), "utf8"))).toEqual(printed());
  });

  const none = () => Promise.reject(new Error("no Playwright here"));

  it("asks for a browser before it clones anything, and --no-open goes without", async () => {
    const sha = cloneOf(REPO, { store: "true" });
    serve({ "acme/store": { id: "1", sha, repo: REPO } });
    const flags = { skip: [], dir, dryRun: false, json: true };
    const run = (more: { open: boolean; dryRun?: boolean }) =>
      runSdkUpgrade(ctx(), "2.39.0", [], { ...flags, ...more }, none);
    await expect(run({ open: true })).rejects.toMatchObject({
      code: ExitCode.USAGE,
      hint: expect.stringContaining("--no-open"),
      remedy: expect.stringContaining("playwright install chromium")
    });
    expect(calls).toEqual(["GET https://registry.npmjs.org/@oxy-hq%2fsdk/2.39.0"]);
    // A dry run opens nothing, so it asks for nothing.
    await run({ open: true, dryRun: true });
    stdout = [];
    await run({ open: false });
    expect(printed().upgraded[0]).toMatchObject({ status: "ready", screens: null });
  });

  it("prints which screens changed, where the pictures are, and what was not opened", async () => {
    const sha = cloneOf(
      REPO,
      { store: "true" },
      "mkdir out; echo '<html></html>' > out/index.html"
    );
    serve({ "acme/store": { id: "1", sha, repo: REPO } });
    // The unchanged build is opened first, after the start that only proves there is a browser.
    const chromium: FakeChromium = new FakeChromium((_context, url) => ({
      app: { environment: "production", buildId: "local" },
      requests: [{ method: "POST", url: `${url}__oxy/beacon`, postData: "oxy-app-ready" }],
      text: chromium.launches === 2 ? "Stores" : "undefined"
    }));
    await upgrade([], { open: true, json: false }, "2.39.0", async () => chromium);
    const text = stdout.join("");
    expect(text).toContain("opened 1 screen; 1 of them changed: look at the pictures");
    expect(text).toContain("  / (desk, only its text; phone, only its text)\n");
    expect(text).toContain(join(dir, "screens", "oxy-hq__shop+store"));

    stdout = [];
    await upgrade([], { json: false });
    expect(stdout.join("")).toContain("not opened");
  });
});
