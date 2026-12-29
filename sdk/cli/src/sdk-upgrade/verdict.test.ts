/**
 * What `oxyc sdk upgrade` says about each app.
 *
 * REAL GIT AND REAL PROCESSES, with `pnpm` replaced by a script on PATH. What
 * is under test is which code each step ran against, and a stubbed runner
 * would only confirm what the test says.
 */

import { chmodSync, mkdirSync, readFileSync, symlinkSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { PwLaunchOptions } from "../checks/playwright.js";
import { commit, git, pkg, repoAt, scratch } from "../testing/app-repo.js";
import { FakeChromium } from "../testing/fake-playwright.js";
import { type Run, runIn, turns } from "./exec.js";
import type { Opener } from "./open-app.js";
import type { Place } from "./places.js";
import { upgradeRepo } from "./upgrade.js";
import { beforeDir, cloneDir } from "./work.js";

afterEach(() => vi.unstubAllEnvs());

/**
 * `pnpm` as the upgrade uses it: `install` puts the declared SDK in
 * `node_modules`, `run <script>` runs the script. `KEEP` is
 * installed whatever is declared. `NEWEST` is what a range resolves to when the version
 * it starts at is not installed yet, the way pnpm treats a lockfile. With `SKIP`
 * it installs nothing and exits with that: 0 is a folder no workspace lists. `REFUSED`
 * is a version it will not install, by a rule of the repository's.
 */
const PNPM = `#!/bin/sh
if [ "$1" = install ]; then
  [ -n "$SKIP" ] && exit "$SKIP"
  [ -n "$REFUSED" ] && grep -qs "\\"$REFUSED\\"" package.json apps/*/package.json && {
    echo "This happened while installing a dependency"
    echo " ERR_PNPM_NO_MATCHING_VERSION too new"; exit 1; }
  for dir in . apps/*; do
    [ -f "$dir/package.json" ] || continue
    v=$(sed -n 's/.*"@oxy-hq\\/sdk": "[\\^~]*\\([0-9.]*\\)".*/\\1/p' "$dir/package.json")
    [ -n "$KEEP" ] && v=$KEEP
    grep -q '"@oxy-hq/sdk": "\\^' "$dir/package.json" && [ -n "$NEWEST" ] &&
      ! grep -qs "\\"$v\\"" "$dir/node_modules/@oxy-hq/sdk/package.json" && v=$NEWEST
    mkdir -p "$dir/node_modules/@oxy-hq/sdk"
    echo "{\\"version\\":\\"$v\\"}" > "$dir/node_modules/@oxy-hq/sdk/package.json"
  done
  exit 0
fi
[ "$1" = run ] && shift
cat "$1.sh" 2>/dev/null | sh
`;
const USES = (version: string) => `grep -q '"${version}"' node_modules/@oxy-hq/sdk/package.json`;

describe("the verdict", { timeout: 30_000 }, () => {
  let work: string;
  beforeEach(() => {
    work = scratch();
    mkdirSync(join(work, "bin"));
    writeFileSync(join(work, "bin/pnpm"), PNPM);
    chmodSync(join(work, "bin/pnpm"), 0o755);
    vi.stubEnv("PATH", `${join(work, "bin")}:${process.env.PATH}`);
  });

  async function upgrade(apps: Record<string, Record<string, string>>, opener?: Opener) {
    const root = repoAt(cloneDir(work, "oxy-hq/shop"));
    const files: Record<string, string> = {
      "pnpm-workspace.yaml": "",
      ".gitignore": "node_modules\n"
    };
    for (const [name, scripts] of Object.entries(apps)) {
      const dir = `apps/${name}`;
      const named = Object.fromEntries(Object.keys(scripts).map((s) => [s, "x"]));
      files[`${dir}/package.json`] = pkg("^2.36.0", named);
      files[`${dir}/build.sh`] = "true";
      for (const [script, body] of Object.entries(scripts)) files[`${dir}/${script}.sh`] = body;
    }
    const sha = commit(root, files);
    const places: Place[] = Object.keys(apps).map((name) => ({
      apps: [`acme/${name}`],
      repo: "oxy-hq/shop",
      dir: `apps/${name}`,
      shas: [sha],
      from: "^2.36.0",
      range: "^2.36.0"
    }));
    const seen: string[] = [];
    const turn = turns(2);
    const again = () =>
      upgradeRepo(
        {
          dir: work,
          version: "2.39.0",
          turn,
          run: runIn(turn),
          opener,
          onDone: (r) => seen.push(r.dir)
        },
        places
      );
    return { root, seen, places, again, reports: await again() };
  }

  it("tells an app the upgrade broke from one that was failing already", async () => {
    const { reports, seen, root } = await upgrade({
      fine: { test: "true" },
      untested: {},
      broken: { test: `echo "TypeError: gone"; ${USES("2.36.0")}` },
      old: { test: "exit 1" },
      both: { typecheck: "exit 1", test: USES("2.36.0") }
    });
    expect(Object.fromEntries(reports.map((r) => [r.dir.slice(5), r.status]))).toEqual({
      fine: "ready",
      untested: "ready_untested",
      broken: "broken_by_upgrade",
      old: "failing_before",
      both: "broken_by_upgrade"
    });
    expect(seen).toHaveLength(5);
    const broken = reports.find((r) => r.dir === "apps/broken");
    expect(broken?.steps.find((s) => s.step === "test")).toMatchObject({
      before: "passes",
      why: ["TypeError: gone"]
    });
    expect(broken?.unreleased_files).toBe(0);
    // Edited on disk, and nothing committed.
    expect(readFileSync(join(root, "apps/fine/package.json"), "utf8")).toContain('"^2.39.0"');
    expect(git(root, "rev-list", "--count", "HEAD")).toBe("1");
  });

  it("says which errors are new when the step failed before too", async () => {
    // Its folder, its timing and the SDK's own path differ between any two runs.
    const old = `echo "$PWD/src/a.ts(1,1): error TS1: old, $(date +%N | cut -c1-3)ms"
v=$(sed 's/[^0-9.]//g' node_modules/@oxy-hq/sdk/package.json)
echo "error TS2: import(node_modules/.pnpm/@oxy-hq+sdk@$v/x)"`;
    const added = `${old}\n${USES("2.36.0")} || echo "src/b.ts(9,9): error TS3: new"`;
    const { reports } = await upgrade({
      same: { typecheck: `${old}\nexit 2`, test: "true" },
      worse: { typecheck: `${added}\nexit 2`, test: "true" }
    });
    const typecheck = reports.map((r) => r.steps.find((s) => s.step === "typecheck"));
    expect(reports.map((r) => r.status)).toEqual(["failing_before", "failing_before"]);
    expect(typecheck[0]).not.toHaveProperty("new_errors");
    expect(typecheck[1]?.new_errors).toEqual(["src/b.ts(9,9): error TS3: new"]);
  });

  it("goes on with the other apps when a package.json is no JSON", async () => {
    const { reports } = await upgrade({ fine: { test: "true" }, odd: { build: "exit 1" } });
    expect(reports).toHaveLength(2);
    const root = cloneDir(work, "oxy-hq/shop");
    const path = join(root, "apps/odd/package.json");
    writeFileSync(path, readFileSync(path, "utf8").replace(/\}\s*$/, ",}"));
    git(root, "commit", "--quiet", "--all", "--message", "odd");
    const places: Place[] = ["fine", "odd"].map((name) => ({
      apps: [`acme/${name}`],
      repo: "oxy-hq/shop",
      dir: `apps/${name}`,
      shas: [git(root, "rev-parse", "HEAD")],
      from: "^2.36.0",
      range: "^2.36.0"
    }));
    const turn = turns(2);
    const run = { dir: work, version: "2.39.0", turn, run: runIn(turn), onDone: () => undefined };
    const statuses = (await upgradeRepo(run, places)).map((r) => r.status);
    expect(statuses).toEqual(["ready", "failing_before"]);
  });

  it("puts the range operator back that a stopped run left out", async () => {
    const { root, again } = await upgrade({ shop: { test: "true" } });
    const path = join(root, "apps/shop/package.json");
    writeFileSync(path, readFileSync(path, "utf8").replace("^2.39.0", "2.39.0"));
    await again();
    expect(readFileSync(path, "utf8")).toContain('"^2.39.0"');
  });

  it("does not take what package.json declares for what is installed", async () => {
    vi.stubEnv("SKIP", "0");
    const { reports } = await upgrade({ shop: { test: "true" } });
    expect(reports[0]?.steps).toMatchObject([
      { step: "install", ok: false, why: ["installed @oxy-hq/sdk (nothing), not 2.39.0"] }
    ]);
    // Nor on the unchanged side: both exited 0, and neither has it.
    expect(reports[0]).toMatchObject({ status: "failed", steps: [{ before: "fails" }] });
  });

  it("does not call an app that installs on neither side one that was failing", async () => {
    vi.stubEnv("SKIP", "1");
    const { reports } = await upgrade({ shop: { test: "true" } });
    expect(reports[0]?.steps).toMatchObject([{ step: "install", ok: false, before: "fails" }]);
    expect(reports[0]?.status).toBe("failed");
  });

  it("tests a fix made in the clone on the next run", async () => {
    const { root, again, reports } = await upgrade({ broken: { test: USES("2.36.0") } });
    expect(reports[0]?.status).toBe("broken_by_upgrade");
    writeFileSync(join(root, "apps/broken/test.sh"), USES("2.39.0"));
    expect((await again())[0]?.status).toBe("ready");
  });

  it("compares with the commit the clone is on now, not the one of an earlier run", async () => {
    const { root, again, reports } = await upgrade({ shop: { test: USES("2.36.0") } });
    expect(reports[0]?.status).toBe("broken_by_upgrade");
    writeFileSync(join(root, "apps/shop/test.sh"), "exit 1");
    git(root, "add", "apps/shop/test.sh");
    git(root, "commit", "--quiet", "--message", "the default branch moved");
    expect((await again())[0]?.status).toBe("failing_before");
  });

  it("installs the version asked for, not the newest one the range allows", async () => {
    vi.stubEnv("NEWEST", "2.99.0");
    const { reports, root } = await upgrade({ fine: { test: USES("2.39.0") } });
    expect(reports[0]?.status).toBe("ready");
    expect(readFileSync(join(root, "apps/fine/package.json"), "utf8")).toContain('"^2.39.0"');
  });

  it("holds the unchanged code to its old SDK when no lockfile does", async () => {
    vi.stubEnv("NEWEST", "2.99.0");
    const apps = { broken: { test: USES("2.36.0") }, old: { test: "exit 1" } };
    const { reports, again } = await upgrade(apps);
    expect(reports.map((r) => r.status)).toEqual(["broken_by_upgrade", "failing_before"]);
    const unchanged = join(beforeDir(work, "oxy-hq/shop"), "apps/broken/package.json");
    expect(readFileSync(unchanged, "utf8")).toContain('"^2.36.0"');
    expect((await again()).map((r) => r.status)).toEqual(["broken_by_upgrade", "failing_before"]);
  });

  it("names a shared package that ships in the app and stays on another SDK", async () => {
    const { root, again, reports } = await upgrade({ shop: { test: "true" } });
    expect(reports[0]?.other_sdks).toEqual([]);
    const path = join(root, "apps/shop/package.json");
    const uses = readFileSync(path, "utf8").replace(
      "{",
      '{ "devDependencies": { "@acme/kit": "workspace:*" },'
    );
    commit(root, { "apps/shop/package.json": uses, "packages/kit/package.json": pkg("2.36.0") });
    const modules = join(root, "packages/kit/node_modules/@oxy-hq/sdk");
    mkdirSync(modules, { recursive: true });
    writeFileSync(join(modules, "package.json"), '{"version":"2.36.0"}');
    mkdirSync(join(root, "apps/shop/node_modules/@acme"), { recursive: true });
    symlinkSync(join(root, "packages/kit"), join(root, "apps/shop/node_modules/@acme/kit"));
    const [report] = await again();
    expect(report).toMatchObject({
      status: "ready",
      other_sdks: [{ dir: "packages/kit", version: "2.36.0" }]
    });
    // Its files would ship with the app too: the package's, and the app's own `package.json`.
    expect(report?.unreleased_files).toBe(2);
  });

  it("says it cannot tell when the old SDK does not install", async () => {
    vi.stubEnv("KEEP", "2.39.0");
    const { reports } = await upgrade({ shop: { test: "exit 1" } });
    expect(reports[0]?.steps.find((s) => s.step === "test")?.before).toBe("not_run");
    expect(reports[0]?.status).toBe("failed");
  });

  it("does not call an app upgraded when the old SDK is what got installed", async () => {
    vi.stubEnv("KEEP", "2.36.0");
    const { reports } = await upgrade({ fine: { test: "true" } });
    expect(reports[0]?.steps).toMatchObject([
      { step: "install", ok: false, why: ["installed @oxy-hq/sdk 2.36.0, not 2.39.0"] }
    ]);
    // An `overrides` entry of the repository does this. Nothing in the app is broken.
    expect(reports[0]).toMatchObject({ status: "failed", steps: [{ before: "passes" }] });
  });

  it("does not blame the upgrade for a version that would not install, and quotes why", async () => {
    vi.stubEnv("REFUSED", "2.39.0");
    const { reports } = await upgrade({ shop: { test: "true" } });
    expect(reports[0]).toMatchObject({
      status: "failed",
      steps: [
        {
          step: "install",
          ok: false,
          before: "passes",
          why: ["ERR_PNPM_NO_MATCHING_VERSION too new"]
        }
      ]
    });
  });

  it("bundles the app's functions as publish does, and compares that too", async () => {
    const { root, again } = await upgrade({ shop: { test: "true" }, old: { test: "true" } });
    const functions = { "send-mail": {}, rollup: { entry: "src/it's.ts" } };
    commit(root, {
      "apps/shop/oxy-app.json": JSON.stringify({ functions }),
      "apps/shop/exec.sh": `${USES("2.36.0")} || { echo "Error: Could not resolve sdk"; exit 1; }`,
      "apps/old/oxy-app.json": JSON.stringify({ functions, build: { outDir: "dist" } }),
      "apps/old/exec.sh": "exit 1"
    });
    const [shop, old] = await again();
    expect(shop).toMatchObject({ status: "broken_by_upgrade" });
    const step = shop?.steps.at(-1);
    expect(step).toMatchObject({
      step: "functions",
      before: "passes",
      why: ["Error: Could not resolve sdk"]
    });
    expect(old).toMatchObject({ status: "failing_before" });
    const [command] = readFileSync(step?.log ?? "", "utf8").split("\n");
    expect(command).toContain(
      `'exec' 'esbuild' 'send-mail=functions/send-mail.ts' 'rollup=src/it'\\''s.ts' '--bundle'`
    );
    expect(command).toMatch(/'--outdir=out\/functions'$/);
  });

  /** Builds a page that says which SDK it was built with, and the address it was built for. */
  const BUILD = `mkdir -p out
echo "<html><head></head><body>$(cat node_modules/@oxy-hq/sdk/package.json)</body></html>" > out/index.html
echo "$OXY_APP_BASE_PATH" > out/base.txt`;

  it("does not blame the upgrade for a step that passes when it is run again", async () => {
    const slow = `${USES("2.36.0")} || [ -e tried ] || { touch tried; echo "Error: too slow"; exit 1; }`;
    const { reports } = await upgrade({
      shop: { test: slow },
      both: { test: "true", build: slow }
    });
    expect(reports.map((r) => r.status)).toEqual(["ready", "ready"]);
    const test = reports[0]?.steps.find((s) => s.step === "test");
    expect(test).toMatchObject({ ok: true, failed_once: ["Error: too slow"] });
    expect(test).not.toHaveProperty("why");
    expect(test).not.toHaveProperty("before");
  });

  it("does not say that a step which passed at the second try timed out", async () => {
    const { places } = await upgrade({ shop: { test: "true" } });
    const turn = turns(2);
    const real = runIn(turn);
    let tries = 0;
    const run: Run = async (command, cwd, log) => {
      const done = await real(command, cwd, log);
      const slow = command === "pnpm run test" && ++tries === 1;
      return slow ? { ...done, ok: false, timedOut: true } : done;
    };
    const again = { dir: work, version: "2.39.0", turn, run, onDone: () => undefined };
    const [report] = await upgradeRepo(again, places);
    const test = report?.steps.find((s) => s.step === "test");
    expect(test).toMatchObject({ ok: true, failed_once: [expect.stringContaining("timed out")] });
    expect(test).not.toHaveProperty("timedOut");
  });

  it("opens an app whose build passed when it was run again, and looks twice at a broken page", async () => {
    const slow = `${USES("2.36.0")} || [ -e tried ] || { touch tried; exit 1; }\n${BUILD}`;
    const { reports } = await upgrade(
      { shop: { test: "true", build: slow } },
      browser("2.39.0", 1)
    );
    expect(reports[0]).toMatchObject({ status: "ready", screens: { opened: 1, compared: true } });
    expect(reports[0]?.steps.at(-1)).toMatchObject({
      step: "open",
      ok: true,
      failed_once: ["TypeError: gone (/ at desk width, and 1 more)"]
    });
  });

  /**
   * A browser on which a build with `broken` in its page throws, the first `times` it is
   * opened. It asks the server it was given.
   */
  function browser(broken: string, times = Number.POSITIVE_INFINITY): Opener {
    let left = times;
    const launch = async (options: PwLaunchOptions) => {
      const address = /127\.0\.0\.1:\d+/.exec(options.args?.[0] ?? "")?.[0];
      const html = await (await fetch(`http://${address}/customer-apps/acme/shop/`)).text();
      const throws = html.includes(broken) && left-- > 0;
      const page = (_context: number, url: string) => ({
        app: { environment: "production", buildId: "local" },
        requests: [{ method: "POST", url: `${url}__oxy/beacon`, postData: "oxy-app-ready" }],
        errors: throws ? [new TypeError("gone")] : []
      });
      return new FakeChromium(page).launch(options);
    };
    return { load: async () => ({ launch }), waits: { drawMs: 150, settleMs: 50 } };
  }

  it("opens both builds, and calls a page only the new SDK breaks broken by the upgrade", async () => {
    const { reports, root } = await upgrade({ shop: { build: BUILD } }, browser("2.39.0"));
    expect(reports[0]).toMatchObject({
      status: "broken_by_upgrade",
      screens: { opened: 1, compared: true }
    });
    expect(reports[0]?.steps.at(-1)).toMatchObject({
      step: "open",
      ok: false,
      before: "passes",
      why: ["TypeError: gone (/ at desk width, and 1 more)"]
    });
    // Built for the address it is opened at, as publish does.
    expect(readFileSync(join(root, "apps/shop/out/base.txt"), "utf8")).toBe(
      "/customer-apps/acme/shop/\n"
    );
  });

  it("does not call a page the old SDK broke too broken by the upgrade", async () => {
    const { reports } = await upgrade({ shop: { test: "true", build: BUILD } }, browser("version"));
    expect(reports[0]).toMatchObject({ status: "ready", screens: { opened: 1, changed: [] } });
  });

  it("says it had nothing to compare with when the unchanged code does not build", async () => {
    const onlyNew = `${USES("2.39.0")} || exit 1\n${BUILD}`;
    const fine = await upgrade({ shop: { build: onlyNew } }, browser("never"));
    expect(fine.reports[0]).toMatchObject({
      status: "ready_untested",
      screens: { compared: false }
    });
  });

  it("cannot say whose fault a broken page is without the unchanged build", async () => {
    const onlyNew = `${USES("2.39.0")} || exit 1\n${BUILD}`;
    const { reports } = await upgrade({ shop: { build: onlyNew } }, browser("2.39.0"));
    expect(reports[0]).toMatchObject({ status: "failed" });
    expect(reports[0]?.steps.at(-1)).toMatchObject({ step: "open", before: "not_run" });
  });

  it("reports a browser that dies as that app's failure, and an app that does not build unopened", async () => {
    const dead: Opener = {
      load: async () => ({ launch: () => Promise.reject(new Error("crashed")) })
    };
    const { reports } = await upgrade(
      { shop: { build: BUILD }, broken: { build: "exit 1" } },
      dead
    );
    const [shop, broken] = reports;
    expect(shop).toMatchObject({ status: "failed", screens: null });
    expect(shop?.steps.at(-1)?.why?.[0]).toContain("crashed");
    expect(broken).toMatchObject({ status: "failing_before", screens: null });
    expect(broken?.steps.map((s) => s.step)).toEqual(["install", "build"]);
  });
});
