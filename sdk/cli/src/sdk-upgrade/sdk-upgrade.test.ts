/**
 * `oxyc sdk upgrade` below the network: the edit, the folder, the clone and the
 * steps, on real git and real processes. What it says of an app: `verdict.test.ts`.
 */

import { spawn } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";
import { readStore } from "../auth/credentials.js";
import type { BuildHistory } from "../commands/apps-client.js";
import { commit, git, pkg, repoAt, scratch } from "../testing/app-repo.js";
import { bump, isExactVersion, reaches, sdkSpec } from "./bump.js";
import { type Run, runIn, runLogged, stepEnv, tellingLines, turns } from "./exec.js";
import { placesIn, type Source, sourceOf } from "./places.js";
import { folderOf } from "./work.js";
import { committedFile, ensureClone, installRoot, unreleasedFiles } from "./workcopy.js";

afterEach(() => vi.unstubAllEnvs());

const app = (org_slug: string, slug: string) => ({ id: `${org_slug}-${slug}`, org_slug, slug });
const manifest = (orgSlug: string, slug: string) => JSON.stringify({ slug, orgSlug });

describe("the edit", () => {
  it("moves the version, keeps the operator, and touches nothing else", () => {
    const before =
      '{\n    "name": "x",\n\t"dependencies": { "@oxy-hq/sdk" : "^2.36.0", "a": "^2.36.0" }\n}';
    expect(bump(before, "2.39.0")).toBe(
      '{\n    "name": "x",\n\t"dependencies": { "@oxy-hq/sdk" : "^2.39.0", "a": "^2.36.0" }\n}'
    );
    expect(bump(pkg("2.36.0"), "2.39.0")).toBe(pkg("2.39.0"));
    expect(bump(pkg("~2.36.0"), "2.39.0")).toBe(pkg("~2.39.0"));
  });

  it("leaves a version declared somewhere else alone", () => {
    for (const spec of ["catalog:", "workspace:*", ">=2.0.0 <3", "latest"]) {
      expect(bump(pkg(spec), "2.39.0")).toBe(pkg(spec));
      expect(sdkSpec(pkg(spec))).toEqual({ kind: "unmovable", spec });
    }
    expect(sdkSpec("{}")).toEqual({ kind: "none" });
  });

  it("never downgrades", () => {
    expect(reaches("^2.39.0", "2.39.0")).toBe(true);
    expect(reaches("^2.40.0", "2.39.9")).toBe(true);
    expect(reaches("^3.0.0", "2.39.0")).toBe(true);
    expect(reaches("^2.9.0", "2.39.0")).toBe(false);
  });

  it("takes an exact version only", () => {
    expect(isExactVersion("2.39.0")).toBe(true);
    for (const no of ["^2.39.0", "2.39", "latest", "2.39.0; rm -rf /"]) {
      expect(isExactVersion(no)).toBe(false);
    }
  });
});

describe("where an app's source is", () => {
  const history = (build: object): BuildHistory =>
    ({ builds: [{ build_id: "b1", is_published: true, ...build }] }) as unknown as BuildHistory;

  it("comes from the live build, and an unrecorded one is said, not guessed", () => {
    const recorded = history({
      source_repo: "git@github.com:oxy-hq/shop.git",
      commit_sha: "abc1234"
    });
    expect(sourceOf(app("acme", "store"), recorded)).toMatchObject({
      repo: "oxy-hq/shop",
      sha: "abc1234"
    });
    expect(
      sourceOf(app("acme", "store"), history({ source_repo: null, commit_sha: "abc1234" }))
    ).toMatchObject({ reason: "source_unrecorded" });
    expect(
      sourceOf(app("acme", "store"), history({ source_repo: "local", commit_sha: "abc1234" }))
    ).toMatchObject({ reason: "source_unrecorded" });
    const option = history({ source_repo: "oxy-hq/shop", commit_sha: "--output=/tmp/x" });
    expect(sourceOf(app("acme", "store"), option)).toMatchObject({ reason: "source_unrecorded" });
    expect(sourceOf(app("acme", "store"), { builds: [] } as unknown as BuildHistory)).toMatchObject(
      { reason: "not_published" }
    );
  });

  function find(files: Record<string, string>, apps: ReturnType<typeof app>[]) {
    const root = repoAt(join(scratch(), "r"));
    const sha = commit(root, files);
    const sources: Source[] = apps.map((a) => ({ app: a, repo: "oxy-hq/shop", sha }));
    return {
      root,
      again: () => placesIn(root, sources, "2.39.0", (path) => committedFile(root, path)),
      ...placesIn(root, sources, "2.39.0", (path) => committedFile(root, path))
    };
  }

  it("is one place for a customer and the staging org published from the same folder", () => {
    const { places, skips } = find(
      { "apps/a/oxy-app.json": manifest("acme", "store"), "apps/a/package.json": pkg("^2.36.0") },
      [app("acme", "store"), app("acme-staging", "store")]
    );
    expect(skips).toEqual([]);
    expect(places).toHaveLength(1);
    expect(places[0]).toMatchObject({
      apps: ["acme/store", "acme-staging/store"],
      dir: "apps/a",
      from: "^2.36.0"
    });
  });

  it("does not choose between two folders with the same slug", () => {
    const { places, skips } = find(
      { "a/oxy-app.json": manifest("one", "store"), "b/oxy-app.json": manifest("two", "store") },
      [app("three", "store")]
    );
    expect(places).toEqual([]);
    expect(skips).toMatchObject([{ app: "three/store", reason: "app_dir_ambiguous" }]);
  });

  it("says why an app has nothing to move", () => {
    const { skips } = find(
      {
        "a/oxy-app.json": manifest("acme", "plain"),
        "a/package.json": "{}",
        "b/oxy-app.json": manifest("acme", "current"),
        "b/package.json": pkg("^2.39.0"),
        "c/oxy-app.json": manifest("acme", "shared"),
        "c/package.json": pkg("catalog:")
      },
      [app("acme", "plain"), app("acme", "current"), app("acme", "shared"), app("acme", "gone")]
    );
    expect(skips.map((s) => s.reason)).toEqual([
      "no_sdk",
      "already_there",
      "sdk_declared_elsewhere",
      "app_dir_not_found"
    ]);
  });

  const lock = (range: string, version: string) => `lockfileVersion: '9.0'

importers:

  .: {}

  apps/a:
    dependencies:
      '@oxy-hq/sdk':
        specifier: ${range}
        version: ${version}(react@19.3.1)

  apps/b:
    dependencies:
      '@oxy-hq/sdk':
        specifier: ${range}
        version: 2.99.0

packages:
`;
  const locked = (files: Record<string, string>) =>
    find(
      {
        "apps/a/oxy-app.json": manifest("acme", "store"),
        "apps/a/package.json": pkg("^2.31.0"),
        ...files
      },
      [app("acme", "store")]
    );

  it("goes by the SDK the lockfile holds, so it takes no app back", () => {
    const at = (version: string, range = "^2.31.0") =>
      locked({ "pnpm-workspace.yaml": "", "pnpm-lock.yaml": lock(range, version) });
    expect(at("2.37.0").places).toMatchObject([{ from: "2.37.0", range: "^2.31.0" }]);
    expect(at("2.39.0").skips).toMatchObject([
      { reason: "already_there", detail: "already on 2.39.0" }
    ]);
    // A lockfile for another range is not what gets installed.
    expect(at("2.40.0", "^2.20.0").places).toMatchObject([{ from: "^2.31.0" }]);
    // Nor is one at a root that is no workspace.
    expect(locked({ "pnpm-lock.yaml": lock("^2.31.0", "2.39.0") }).places).toHaveLength(1);
  });

  it("reads past the part pnpm 12 writes about itself, which has a folder `.` too", () => {
    const itself = `---
lockfileVersion: '9.0'

importers:

  .:
    packageManagerDependencies:
      pnpm:
        specifier: 12.29.0
        version: 12.29.0

---
`;
    const app = `lockfileVersion: '9.0'

importers:

  .:
    dependencies:
      '@oxy-hq/sdk':
        specifier: ^2.31.0
        version: 2.37.0(react@19.3.1)

packages:
`;
    const from = (text: string) => locked({ "apps/a/pnpm-lock.yaml": text }).places[0]?.from;
    expect(from(app)).toBe("2.37.0");
    expect(from(itself + app)).toBe("2.37.0");
  });

  it("reads npm's lockfile too", () => {
    const npm = (range: string) =>
      JSON.stringify({
        packages: {
          "": { dependencies: { "@oxy-hq/sdk": range } },
          "node_modules/@oxy-hq/sdk": { version: "2.37.0" }
        }
      });
    const from = (range: string) =>
      locked({ "apps/a/package-lock.json": npm(range) }).places[0]?.from;
    expect(from("^2.31.0")).toBe("2.37.0");
    expect(from("^2.20.0")).toBe("^2.31.0");
  });

  it("still finds the app on a second run, when the file on disk already has the new version", () => {
    const found = find(
      { "oxy-app.json": manifest("acme", "store"), "package.json": pkg("^2.36.0") },
      [app("acme", "store")]
    );
    writeFileSync(join(found.root, "package.json"), pkg("^2.39.0"));
    expect(found.again().places).toMatchObject([{ dir: ".", from: "^2.36.0" }]);
  });
});

describe("an app's folder of logs and pictures", () => {
  it("is its own", () => {
    const of = (repo: string, dir: string) =>
      folderOf({ repo, dir, apps: [], shas: [], from: "", range: "" });
    expect(of("oxy-hq/shop", "oxy")).not.toBe(of("oxy-hq/shop-oxy", "."));
    expect(of("oxy-hq/shop", "apps/a_b")).not.toBe(of("oxy-hq/shop", "apps/a/b"));
  });
});

describe("a clone", () => {
  it("is used only once it is whole", async () => {
    const dest = join(scratch(), "r");
    const half = async (ok: boolean) =>
      ensureClone(
        async (_command, _cwd, log) => {
          expect(existsSync(`${dest}.partial/old`)).toBe(false);
          mkdirSync(join(`${dest}.partial`, ".git"), { recursive: true });
          writeFileSync(join(`${dest}.partial`, "old"), "");
          return { ok, seconds: 0, log };
        },
        "oxy-hq/shop",
        dest,
        "x.log"
      );
    expect((await half(false)).ok).toBe(false);
    expect(existsSync(dest)).toBe(false);
    expect((await half(true)).ok).toBe(true);
    expect(existsSync(join(dest, ".git"))).toBe(true);
  });

  it("is made with the person's own GitHub sign-in, which no step gets", async () => {
    vi.stubEnv("GH_TOKEN", "g");
    const seen: Array<string | undefined> = [];
    const dest = join(scratch(), "r");
    const run: Run = async (_command, _cwd, log, options) => {
      seen.push(options?.env?.GH_TOKEN);
      return { ok: false, seconds: 0, log };
    };
    await ensureClone(run, "oxy-hq/shop", dest, "x.log");
    const log = join(scratch(), "a.log");
    await runIn(turns(1))('echo "[$GH_TOKEN]"', scratch(), log, { env: process.env });
    await runIn(turns(1))('echo "[$GH_TOKEN]"', scratch(), `${log}2`);
    expect(seen).toEqual(["g"]);
    expect(readFileSync(log, "utf8")).toContain("[g]");
    expect(readFileSync(`${log}2`, "utf8")).toContain("[]");
  });

  it("counts what would ship besides the upgrade by content, not by ancestry", async () => {
    const root = repoAt(join(scratch(), "r"));
    commit(root, { "a/x.ts": "1", "a/package.json": "{}" });
    git(root, "checkout", "--quiet", "-b", "release");
    const live = commit(root, { "a/x.ts": "2" });
    git(root, "checkout", "--quiet", "main");
    // The same content, squash-merged: `live` is not an ancestor, and nothing differs.
    commit(root, { "a/x.ts": "2", "b/other.ts": "1" });
    expect(await unreleasedFiles(root, ["a"], live)).toBe(0);
    expect(await unreleasedFiles(root, ["a", "b"], live)).toBe(1);
    // Another dependency is another app: `package.json` counts.
    commit(root, { "a/x.ts": "3", "a/y.ts": "1", "a/package.json": '{"v":1}' });
    expect(await unreleasedFiles(root, ["a"], live)).toBe(3);
    expect(await unreleasedFiles(root, ["a"], "0".repeat(40))).toBeUndefined();
  });

  it("installs where pnpm would: at the nearest workspace, or in the app", () => {
    const root = scratch();
    mkdirSync(join(root, "apps/a"), { recursive: true });
    mkdirSync(join(root, "apps/b"), { recursive: true });
    expect(installRoot(root, "apps/a")).toBe("apps/a");
    // The root's own tools: pnpm does not install a folder below it from there.
    writeFileSync(join(root, "pnpm-lock.yaml"), "");
    expect(installRoot(root, "apps/a")).toBe("apps/a");
    writeFileSync(join(root, "pnpm-workspace.yaml"), "");
    writeFileSync(join(root, "apps/b/pnpm-workspace.yaml"), "");
    expect(installRoot(root, "apps/a")).toBe(".");
    expect(installRoot(root, "apps/b")).toBe("apps/b");
  });
});

describe("a step", () => {
  it("runs in UTC, and inherits no token but the package registry's", () => {
    const kept = { PATH: "/bin", SSH_AUTH_SOCK: "/s", NPM_TOKEN: "n", NODE_AUTH_TOKEN: "n" };
    const dropped = [
      "OXY_TOKEN",
      "OXYC_YES",
      "GH_TOKEN",
      "OPENAI_API_KEY",
      "AWS_SECRET_ACCESS_KEY",
      "STRIPE_SECRET_KEY"
    ];
    const env = stepEnv({
      ...kept,
      ...Object.fromEntries(dropped.map((name) => [name, "secret"])),
      TZ: "Asia/Bangkok"
    });
    expect(env).toMatchObject({ ...kept, TZ: "UTC", CI: "1" });
    expect(Object.keys(env).filter((name) => dropped.includes(name))).toEqual([]);
  });

  it("starts an oxyc that is not signed in", () => {
    const login = join(scratch(), "credentials.json");
    writeFileSync(login, JSON.stringify({ "app.example.com": { token: "secret" } }));
    vi.stubEnv("OXY_CREDENTIALS_PATH", login);
    expect(Object.keys(readStore())).toEqual(["app.example.com"]);
    vi.stubEnv("OXY_CREDENTIALS_PATH", stepEnv().OXY_CREDENTIALS_PATH);
    expect(readStore()).toEqual({});
  });

  it("fails on a non-zero exit and on a timeout, and ends what it started", async () => {
    const dir = scratch();
    expect(await runLogged("exit 3", dir, join(dir, "a.log"))).toMatchObject({ ok: false });
    const late = await runLogged("(sleep 1; touch late) & wait", dir, join(dir, "b.log"), {
      timeoutMs: 100
    });
    expect(late).toMatchObject({ ok: false, timedOut: true });
    await new Promise((go) => setTimeout(go, 1300));
    expect(existsSync(join(dir, "late"))).toBe(false);
  });

  it("leaves nothing running when it passes: a server it forgot would keep its port", async () => {
    const dir = scratch();
    const command = "(sleep 1; touch late) & exit 0";
    expect(await runLogged(command, dir, join(dir, "a.log"))).toMatchObject({ ok: true });
    await new Promise((go) => setTimeout(go, 1300));
    expect(existsSync(join(dir, "late"))).toBe(false);
  });

  it("does not outlive the command when that is told to stop", async () => {
    const dir = scratch();
    const exec = join(import.meta.dirname, "exec.ts");
    const script = `import { runLogged } from ${JSON.stringify(exec)};
      await runLogged("touch started; sleep 1; touch late", ${JSON.stringify(dir)}, ${JSON.stringify(join(dir, "x.log"))});`;
    const child = spawn(process.execPath, ["--input-type=module", "-e", script], {
      stdio: "ignore"
    });
    const ended = new Promise((go) => child.on("exit", (_code, signal) => go(signal)));
    await vi.waitFor(() => expect(existsSync(join(dir, "started"))).toBe(true), 5000);
    child.kill("SIGTERM");
    expect(await ended).toBe("SIGTERM");
    await new Promise((go) => setTimeout(go, 1300));
    expect(existsSync(join(dir, "late"))).toBe(false);
  });

  it("does not outlive a command that ends in an error", async () => {
    const dir = scratch();
    const exec = join(import.meta.dirname, "exec.ts");
    const script = `import { existsSync } from "node:fs";
      import { runLogged } from ${JSON.stringify(exec)};
      runLogged("touch started; sleep 1; touch late", ${JSON.stringify(dir)}, ${JSON.stringify(join(dir, "x.log"))});
      setInterval(() => existsSync(${JSON.stringify(join(dir, "started"))}) && process.exit(1), 10);`;
    const child = spawn(process.execPath, ["--input-type=module", "-e", script], {
      stdio: "ignore"
    });
    expect(await new Promise((go) => child.on("exit", go))).toBe(1);
    await new Promise((go) => setTimeout(go, 1300));
    expect(existsSync(join(dir, "started"))).toBe(true);
    expect(existsSync(join(dir, "late"))).toBe(false);
  });

  it("waits its turn, and a failed step gives its turn back", async () => {
    const dir = scratch();
    const run = runIn(turns(2));
    const command = "echo in >> n; sleep 0.1; wc -l < n; echo out >> n; exit 1";
    // Each asks again when it is done: a turn given back twice only shows on a later arrival.
    await Promise.all(
      [1, 2, 3, 4].map(async (i) => {
        await run(command, dir, join(dir, `${i}.log`));
        await run(command, dir, join(dir, `${i}.log`));
      })
    );
    let now = 0;
    let most = 0;
    for (const line of readFileSync(join(dir, "n"), "utf8").trim().split("\n")) {
      now += line === "in" ? 1 : -1;
      most = Math.max(most, now);
    }
    expect(most).toBe(2);
    expect(now).toBe(0);
  });

  it("quotes the lines that say what went wrong", () => {
    const log = join(scratch(), "x.log");
    writeFileSync(
      log,
      "$ pnpm test\nok 1\n\u001b[31mFAIL\u001b[0m a.test.ts\nTypeError: nope\nbye\n# exit 1"
    );
    const run = { ok: false, seconds: 600, log };
    expect(tellingLines(run)).toEqual(["FAIL a.test.ts", "TypeError: nope"]);
    expect(tellingLines({ ...run, timedOut: true })[0]).toBe("timed out after 600s");
  });
});
