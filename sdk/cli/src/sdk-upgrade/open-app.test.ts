/**
 * Opening an app before and after its upgrade: what is called broken, what is
 * shown to a person, and what is said about the rest.
 *
 * The browser is the scripted stand-in the promote checks are tested with. The
 * real one is `open-app.real.test.ts`.
 */

import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { fakePng } from "../testing/fake-page.js";
import { FakeChromium, type PageScript } from "../testing/fake-playwright.js";
import { openApp } from "./open-app.js";

const WHITE = [255, 255, 255, 255] as const;
const BLACK = [0, 0, 0, 255] as const;
const BASE = "/customer-apps/acme/store/";

let dir: string;
beforeEach(() => {
  dir = mkdtempSync(join(tmpdir(), "oxyc-open-"));
  for (const build of ["now", "before"]) {
    mkdirSync(join(dir, build));
    writeFileSync(join(dir, build, "index.html"), "<html><head></head><body></body></html>");
  }
});
afterEach(() => {
  vi.restoreAllMocks();
  rmSync(dir, { recursive: true, force: true });
});

interface Screen extends PageScript {
  /** It draws nothing, so it never says it is ready. */
  blank?: boolean;
}
type Screens = (path: string) => Screen;

/** A page of the stand-in for one address, linking to `stores`. */
function scripted(url: string, screens: Screens): PageScript {
  const root = url.slice(0, url.indexOf(BASE) + BASE.length);
  const { blank, ...screen } = screens(url.slice(root.length));
  const beacon = { method: "POST", url: `${root}__oxy/beacon`, postData: "oxy-app-ready" };
  return {
    app: { environment: "production", buildId: "local" },
    links: [`${root}stores`],
    text: "Stores",
    requests: blank ? [] : [beacon],
    ...screen
  };
}

/** The unchanged build is the first one a browser is started for. */
async function open(before: Screens | undefined, now: Screens, declared?: unknown) {
  const chromium: FakeChromium = new FakeChromium((_context, url) =>
    scripted(url, before && chromium.launches === 1 ? before : now)
  );
  const result = await openApp({
    app: "acme/store",
    now: join(dir, "now"),
    before: before && join(dir, "before"),
    declared,
    pictures: join(dir, "pictures"),
    log: join(dir, "open.log"),
    opener: { load: async () => chromium, waits: { drawMs: 150, settleMs: 5 } }
  });
  return { ...result, chromium, log: readFileSync(join(dir, "open.log"), "utf8") };
}

const fine: Screens = () => ({});
const on =
  (path: string, screen: Screen): Screens =>
  (at) =>
    at === path ? screen : {};

describe("opening an app before and after", () => {
  it("finds nothing when both builds show the same", async () => {
    const { problems, screens, chromium } = await open(fine, fine);
    expect(problems).toEqual([]);
    expect(screens).toEqual({
      opened: 2,
      not_opened: 0,
      compared: true,
      changed: [],
      unjudged: []
    });
    expect(chromium.compared).toBe(4);
    expect(existsSync(join(dir, "pictures"))).toBe(false);
  });

  it("calls a screen that throws only with the new SDK a problem", async () => {
    const thrown = { errors: [new TypeError("gone is not a function")] };
    const { problems } = await open(fine, on("stores", thrown));
    expect(problems).toEqual([
      "TypeError: gone is not a function (/stores at desk width, and 1 more)"
    ]);
  });

  it("does not blame the upgrade for what the app did already", async () => {
    const failing = (port: number, hash: string) => ({
      errors: [new Error(`no module http://127.0.0.1:${port}${BASE}assets/a-${hash}.js`)]
    });
    const { problems, log } = await open(
      on("stores", failing(1, "AbCd_123")),
      on("stores", failing(2, "Zz-99xyz"))
    );
    expect(problems).toEqual([]);
    expect(log).toContain("/stores at desk width: before the upgrade too: Error: no module");
  });

  it("knows an old fault under the name the minifier gave it this time", async () => {
    const faults = (name: string) => ({
      errors: [
        new TypeError(`${name}.rows.map is not a function`),
        new TypeError(`(0 , ${name}.default) is not a function`),
        new ReferenceError(`Cannot access '${name}' before initialization`),
        new TypeError(`Cannot destructure property 'id' of '${name}' as it is undefined.`)
      ]
    });
    const { problems } = await open(on("stores", faults("t")), on("stores", faults("n$")));
    expect(problems).toEqual([]);
    const other = (what: string) => ({ errors: [new TypeError(what)] });
    for (const [was, is] of [
      ["t.map is not a function", "t.get is not a function"],
      ["undefined (reading 'id')", "undefined (reading 'sku')"]
    ] as const) {
      const found = await open(on("stores", other(was)), on("stores", other(is)));
      expect(found.problems).toEqual([`TypeError: ${is} (/stores at desk width, and 1 more)`]);
    }
  });

  it("does not blame the upgrade on a screen the unchanged build never got to", async () => {
    const real = Date.now;
    let late = 0;
    vi.spyOn(Date, "now").mockImplementation(() => real() + late);
    const throwsOn = (path: string): Screen => (path === "b" ? { errors: [new Error("old")] } : {});
    // Opening `a` of the unchanged build takes its whole time.
    const slow: Screens = (path) => {
      if (path === "a") late = 5 * 60_000;
      return throwsOn(path);
    };
    const { problems, screens, log } = await open(slow, throwsOn, ["/a", "/b"]);
    expect(problems).toEqual([]);
    expect(screens).toMatchObject({ opened: 2, compared: true });
    expect(screens.unjudged).toEqual(
      expect.arrayContaining(["/b at desk width", "/b at phone width"])
    );
    expect(log).toContain(
      "/b at desk width: not opened before the upgrade, so it may be old: Error: old"
    );
  });

  it("calls a page that comes up blank a problem, and opens no more of it", async () => {
    const blank: Screens = () => ({ blank: true, shot: fakePng(2, 2, BLACK) });
    const { problems, screens } = await open(fine, blank);
    expect(problems).toEqual(["drew nothing (/ at desk width, and 1 more)"]);
    expect(screens).toMatchObject({ opened: 1, not_opened: 1 });
    expect(screens.changed.map((c) => c.viewport)).toEqual(["desk", "phone"]);
  });

  it("says it cannot judge a screen that was blank before too", async () => {
    const { problems, screens } = await open(
      on("stores", { blank: true }),
      on("stores", { blank: true })
    );
    expect(problems).toEqual([]);
    expect(screens.unjudged).toEqual(["/stores at desk width", "/stores at phone width"]);
  });

  it("keeps both pictures of a screen that looks different, and calls it no problem", async () => {
    const redrawn = { shot: fakePng(2, 2, WHITE, (x) => (x === 0 ? BLACK : undefined)) };
    const { problems, screens } = await open(fine, on("stores", redrawn));
    expect(problems).toEqual([]);
    const pictures = join(dir, "pictures");
    expect(screens.changed[0]).toEqual({
      screen: "/stores",
      viewport: "desk",
      before: join(pictures, "stores-desk-before.png"),
      after: join(pictures, "stores-desk-after.png"),
      diff: join(pictures, "stores-desk-diff.png")
    });
    expect(readFileSync(join(pictures, "stores-desk-after.png"))).toEqual(redrawn.shot);
    expect(readFileSync(join(pictures, "stores-desk-before.png"))).not.toEqual(redrawn.shot);
  });

  it("reports a word that changed though too few pixels did", async () => {
    const { screens } = await open(fine, on("", { text: "undefined" }));
    expect(screens.changed).toMatchObject([
      { screen: "/", viewport: "desk", diff: null },
      { screen: "/", viewport: "phone", diff: null }
    ]);
  });

  it("without a build to compare with, still finds a blank page, and says it compared nothing", async () => {
    const good = await open(undefined, fine);
    expect(good).toMatchObject({ problems: [], screens: { compared: false, unjudged: [] } });
    const bad = await open(undefined, () => ({ blank: true }));
    expect(bad.problems).toEqual(["drew nothing (/ at desk width, and 1 more)"]);
  });

  it("opens the screens the app declares, and counts the ones it links to and did not open", async () => {
    const { screens, chromium } = await open(fine, fine, ["/", "/orders"]);
    expect(screens).toMatchObject({ opened: 2, not_opened: 1 });
    expect(new Set(chromium.shots.map((shot) => shot.url.split(BASE)[1]))).toEqual(
      new Set(["", "orders"])
    );
  });

  it("opens a tab that is only a query, and counts what it could not reach", async () => {
    const tabs: Screens = (path) => ({
      links: [`http://127.0.0.1${BASE}`, "https://elsewhere.test/"].concat(
        path === "" ? [`${BASE}?view=tax`, `${BASE}logo.png`] : [`${BASE}?view=tax&month=11`]
      )
    });
    const { screens, chromium } = await open(tabs, tabs);
    expect(new Set(chromium.shots.map((shot) => shot.url.split(BASE)[1]))).toEqual(
      new Set(["", "?view=tax"])
    );
    // The month is linked from inside the tab, one step further than is opened.
    expect(screens).toMatchObject({ opened: 2, not_opened: 1 });
  });

  it("opens the screens an app keeps in the hash, and tells them apart from a place on a page", async () => {
    const routes: Screens = (path) => ({
      links: [`${BASE}#/kpi`, `${BASE}#/kpi/margin`, `${BASE}#top`, `${BASE}#`],
      errors: path === "#/kpi" ? [new Error("gone")] : []
    });
    const { screens, problems } = await open((path) => ({ ...routes(path), errors: [] }), routes);
    expect(screens).toMatchObject({ opened: 3, not_opened: 0 });
    expect(problems).toEqual(["Error: gone (/#/kpi at desk width, and 1 more)"]);
    const declared = await open(routes, routes, ["#/kpi"]);
    expect(declared.screens).toMatchObject({ opened: 1, not_opened: 2 });
  });

  it("opens thirty screens at most, and says how many are left", async () => {
    const many: Screens = () => ({
      links: Array.from({ length: 34 }, (_, i) => `${BASE}s${i}`)
    });
    const { screens } = await open(many, many);
    expect(screens).toMatchObject({ opened: 30, not_opened: 5 });
  });

  it("still opens a screen the new build no longer links to", async () => {
    const { screens, problems } = await open(fine, (path) => ({
      links: [],
      errors: path === "stores" ? [new Error("gone")] : []
    }));
    expect(screens.opened).toBe(2);
    expect(problems).toEqual(["Error: gone (/stores at desk width, and 1 more)"]);
  });

  it("gives both builds one clock and one time zone", async () => {
    const { chromium } = await open(fine, fine);
    const clocks = chromium.initScripts.map(({ arg }) => arg).filter((arg) => !Array.isArray(arg));
    expect(clocks.length).toBeGreaterThan(4);
    expect(new Set(clocks).size).toBe(1);
    expect(chromium.launchOptions.map(({ env }) => env?.TZ)).toEqual(["UTC", "UTC"]);
  });

  it("leaves no picture of an earlier run", async () => {
    mkdirSync(join(dir, "pictures"));
    writeFileSync(join(dir, "pictures/stores-desk-after.png"), "old");
    await open(fine, fine);
    expect(existsSync(join(dir, "pictures"))).toBe(false);
  });

  it("hands the browser no credential and one address", async () => {
    process.env.OXY_TOKEN = "secret";
    try {
      const { chromium } = await open(fine, fine);
      expect(chromium.launchOptions).toHaveLength(2);
      for (const { env, args, chromiumSandbox } of chromium.launchOptions) {
        expect(JSON.stringify(env)).not.toContain("secret");
        expect(args?.[0]).toMatch(/MAP 127\.0\.0\.1:\d+ 127\.0\.0\.1, MAP \* ~NOTFOUND$/);
        expect(chromiumSandbox).toBe(true);
      }
    } finally {
      delete process.env.OXY_TOKEN;
    }
  });
});
