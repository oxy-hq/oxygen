// The SDK source these tests load reads `window`.
/// <reference lib="dom" />
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path, { join } from "node:path";
import { runInNewContext } from "node:vm";
import type { AddressInfo } from "node:net";
import { createServer } from "vite";
import type { ConfigEnv, ResolvedConfig, UserConfig, ViteDevServer } from "vite";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import {
  _resetCustomAppManifestCacheForTest,
  loadCustomAppManifest
} from "../../typescript/src/custom-app/manifest.js";
import oxyApp, { appManifestValidator, manifestWarnings, resolveBase, validateManifest } from "./index.js";

describe("validateManifest", () => {
  test("accepts a v2 identity-only manifest", () => {
    expect(
      validateManifest({ schemaVersion: 2, slug: "my-app", name: "My App" })
    ).toEqual([]);
  });

  test("accepts a manifest with optional orgSlug and projectId hints", () => {
    expect(
      validateManifest({
        schemaVersion: 2,
        slug: "my-app",
        orgSlug: "acme",
        projectId: "00000000-0000-0000-0000-000000000001"
      })
    ).toEqual([]);
  });

  test("rejects v1 schemaVersion", () => {
    const errs = validateManifest({ schemaVersion: 1, slug: "x" });
    expect(errs.some((e) => e.includes("schemaVersion"))).toBe(true);
  });

  test("rejects v1 leakage (products field)", () => {
    const errs = validateManifest({
      schemaVersion: 2,
      slug: "x",
      products: { foo: {} }
    });
    expect(errs.some((e) => e.includes("v1 fields"))).toBe(true);
  });

  test("rejects v1 leakage (writers field)", () => {
    const errs = validateManifest({
      schemaVersion: 2,
      slug: "x",
      writers: { foo: {} }
    });
    expect(errs.some((e) => e.includes("v1 fields"))).toBe(true);
  });

  test("rejects missing slug", () => {
    const errs = validateManifest({ schemaVersion: 2 });
    expect(errs.some((e) => e.includes("`slug` is required"))).toBe(true);
  });

  test("rejects malformed slug (uppercase)", () => {
    const errs = validateManifest({ schemaVersion: 2, slug: "MyApp" });
    expect(errs.some((e) => e.includes("malformed"))).toBe(true);
  });

  test("rejects malformed slug (starts with dash)", () => {
    const errs = validateManifest({ schemaVersion: 2, slug: "-bad" });
    expect(errs.some((e) => e.includes("malformed"))).toBe(true);
  });

  // The cases that used to build cleanly and then 422 at `oxy publish` — the
  // whole reason to catch them at build.
  test("rejects malformed slug (trailing dash)", () => {
    const errs = validateManifest({ schemaVersion: 2, slug: "app-" });
    expect(errs.some((e) => e.includes("malformed"))).toBe(true);
  });

  test("rejects malformed slug (double dash)", () => {
    const errs = validateManifest({ schemaVersion: 2, slug: "a--b" });
    expect(errs.some((e) => e.includes("malformed"))).toBe(true);
  });

  test("rejects malformed slug (underscore)", () => {
    const errs = validateManifest({ schemaVersion: 2, slug: "my_app" });
    expect(errs.some((e) => e.includes("malformed"))).toBe(true);
  });

  test("rejects malformed slug (over 63 chars)", () => {
    const errs = validateManifest({ schemaVersion: 2, slug: "a".repeat(64) });
    expect(errs.some((e) => e.includes("malformed"))).toBe(true);
  });

  test("accepts a valid hyphenated slug", () => {
    const errs = validateManifest({ schemaVersion: 2, slug: "oltp-bookings" });
    expect(errs.some((e) => e.includes("malformed"))).toBe(false);
  });

  test("rejects a path-traversal function name", () => {
    const errs = validateManifest({
      schemaVersion: 2,
      slug: "app",
      functions: { "../../x": { route: true } }
    });
    expect(errs.some((e) => e.includes("function name") && e.includes("malformed"))).toBe(true);
  });

  test("rejects functions declared as an array", () => {
    const errs = validateManifest({
      schemaVersion: 2,
      slug: "app",
      functions: []
    });
    expect(errs.some((e) => e.includes("functions must be an object"))).toBe(true);
  });

  test("accepts a valid functions map", () => {
    const errs = validateManifest({
      schemaVersion: 2,
      slug: "app",
      functions: { notify: { route: true } }
    });
    expect(errs.some((e) => e.includes("function name"))).toBe(false);
  });

  test("rejects a notify kind in Oxygen's reserved namespace", () => {
    const errs = validateManifest({
      schemaVersion: 2,
      slug: "app",
      functions: {
        watch: { notify: { kinds: { "oxy.anomaly": {}, "oxygen.tank_low": {}, late: {} } } }
      }
    });
    expect(errs.filter((e) => e.includes("reserved for Oxygen's own notices"))).toEqual([
      expect.stringContaining('function "watch" declares notify kind "oxy.anomaly"')
    ]);
  });

  test("rejects missing schemaVersion as if it were v1", () => {
    const errs = validateManifest({ slug: "x" });
    expect(errs.some((e) => e.includes("schemaVersion"))).toBe(true);
  });
});

describe("resolveBase", () => {
  const savedEnv = process.env.OXY_APP_BASE_PATH;
  beforeEach(() => {
    delete process.env.OXY_APP_BASE_PATH;
  });
  afterEach(() => {
    if (savedEnv === undefined) delete process.env.OXY_APP_BASE_PATH;
    else process.env.OXY_APP_BASE_PATH = savedEnv;
  });

  test("env var wins over manifest", () => {
    process.env.OXY_APP_BASE_PATH = "/customer-apps/from-env/x/";
    expect(
      resolveBase({ schemaVersion: 2, slug: "from-manifest", orgSlug: "y" })
    ).toBe("/customer-apps/from-env/x/");
  });

  test("env var gets a trailing slash if absent", () => {
    process.env.OXY_APP_BASE_PATH = "/customer-apps/x/y";
    expect(resolveBase(null)).toBe("/customer-apps/x/y/");
  });

  test("derives base from manifest orgSlug + slug when env unset", () => {
    expect(
      resolveBase({ schemaVersion: 2, slug: "store-pulse", orgSlug: "acme" })
    ).toBe("/customer-apps/acme/store-pulse/");
  });

  test("falls back to / when neither env nor manifest hints exist", () => {
    expect(resolveBase({ schemaVersion: 2, slug: "x" })).toBe("/");
    expect(resolveBase(null)).toBe("/");
  });

  test("manifest with only one of orgSlug/slug also falls back to /", () => {
    expect(resolveBase({ schemaVersion: 2, slug: "x" })).toBe("/");
    expect(
      resolveBase({ schemaVersion: 2, slug: "x", orgSlug: "" })
    ).toBe("/");
  });
});

describe("the notification catalogue", () => {
  const CATALOGUE = {
    schemaVersion: 2,
    slug: "store-ops",
    functions: { temps: { notify: { kinds: { temp_alarm: {} } } } },
    notifications: {
      categories: { "operations/food-safety": { label: "Food safety" } },
      kinds: { temp_alarm: { category: "operations/food-safety", level: "critical" } }
    }
  };

  test("accepts a valid one", () => {
    expect(validateManifest(CATALOGUE)).toEqual([]);
    expect(manifestWarnings(CATALOGUE)).toEqual([]);
  });

  test("rejects what oxyc publish refuses, naming where", () => {
    const errs = validateManifest({
      ...CATALOGUE,
      notifications: {
        kinds: { temp_alarm: { category: "finance", level: "urgent" } }
      }
    });
    expect(errs).toEqual([
      expect.stringMatching(/^notifications\.kinds\.temp_alarm\.category: .*"finance"/),
      expect.stringMatching(/^notifications\.kinds\.temp_alarm\.level: .*"urgent"/)
    ]);
  });

  test("warns, without rejecting, about a kind no function sends", () => {
    const m = {
      ...CATALOGUE,
      notifications: { kinds: { temp_alarm: {}, unsent: {} } }
    };
    expect(validateManifest(m)).toEqual([]);
    expect(manifestWarnings(m)).toEqual([
      "notifications.kinds.unsent: no function declares it under notify.kinds, so nothing can send it yet"
    ]);
  });

  describe("fails `pnpm dev` and `pnpm build` early", () => {
    let dir = "";
    beforeEach(() => {
      dir = mkdtempSync(join(tmpdir(), "oxy-vite-plugin-"));
    });
    afterEach(() => {
      rmSync(dir, { recursive: true, force: true });
      vi.restoreAllMocks();
    });

    const configure = (manifest: unknown, command: ConfigEnv["command"]) => {
      writeFileSync(join(dir, "oxy-app.json"), JSON.stringify(manifest));
      const plugin = oxyApp();
      const hook = plugin.config as (c: UserConfig, e: ConfigEnv) => UserConfig;
      return () => hook({ root: dir }, { command, mode: "development" });
    };
    const bad = { ...CATALOGUE, notifications: { kinds: { temp_alarm: { level: "urgent" } } } };

    for (const command of ["serve", "build"] as const) {
      test(`throws on ${command}, with no v1 migration link for a catalogue error`, () => {
        const run = configure(bad, command);
        expect(run).toThrow(/notifications\.kinds\.temp_alarm\.level/);
        expect(run).not.toThrow(/Migration guide/);
      });
    }

    test("prints warnings and carries on", () => {
      const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
      const run = configure({ ...CATALOGUE, notifications: { kinds: { unsent: {} } } }, "serve");
      expect(run).not.toThrow();
      expect(warn).toHaveBeenCalledWith(
        expect.stringContaining("notifications.kinds.unsent: no function declares it")
      );
    });

    test("still links the migration guide for a v1 manifest", () => {
      expect(configure({ schemaVersion: 1, slug: "x" }, "build")).toThrow(/Migration guide/);
    });
  });
});

// The plugin ships an inlined copy of the SDK's validator, frozen at the plugin's
// last release. An app's own SDK is newer or older than that copy, so the app's
// is the one that knows the fields the app can use.
describe("the app's own SDK validates the manifest", () => {
  let dir = "";
  beforeEach(() => {
    dir = mkdtempSync(join(tmpdir(), "oxy-vite-plugin-sdk-"));
    vi.spyOn(console, "warn").mockImplementation(() => {});
  });
  afterEach(() => {
    rmSync(dir, { recursive: true, force: true });
    vi.restoreAllMocks();
  });

  // A manifest field no validator in this repo knows, so the inlined copy warns.
  const MANIFEST = { schemaVersion: 2, slug: "app", fieldFromANewerSdk: true };

  const installSdk = (manifestModule: string | null) => {
    const sdk = join(dir, "node_modules", "@oxy-hq", "sdk");
    mkdirSync(sdk, { recursive: true });
    writeFileSync(
      join(sdk, "package.json"),
      JSON.stringify({
        name: "@oxy-hq/sdk",
        version: "9.9.9",
        exports: { "./manifest": { require: "./manifest.cjs", default: "./manifest.cjs" } }
      })
    );
    if (manifestModule !== null) writeFileSync(join(sdk, "manifest.cjs"), manifestModule);
  };

  const build = () => {
    writeFileSync(join(dir, "oxy-app.json"), JSON.stringify(MANIFEST));
    const hook = oxyApp().config as (c: UserConfig, e: ConfigEnv) => UserConfig;
    return () => hook({ root: dir }, { command: "build", mode: "production" });
  };
  const warnings = () =>
    vi.mocked(console.warn).mock.calls.map((c) => String(c[0])).filter((m) => m.includes("oxy-app.json:"));

  test("uses the validator of the SDK installed under the project root", () => {
    installSdk("exports.validateOxyAppManifest = () => [];");
    expect(build()).not.toThrow();
    expect(warnings()).toEqual([]);
  });

  test("uses the SDK's errors too", () => {
    installSdk(
      'exports.validateOxyAppManifest = () => [{ level: "error", path: "x", message: "from the app sdk" }];'
    );
    expect(build()).toThrow(/x: from the app sdk/);
  });

  test("finds the app's SDK when Vite's root is a relative path", () => {
    installSdk(
      'exports.validateOxyAppManifest = () => [{ level: "error", path: "x", message: "from the app sdk" }];'
    );
    const relative = path.relative(process.cwd(), dir);
    expect(path.isAbsolute(relative)).toBe(false);
    const errs = appManifestValidator(relative)(MANIFEST);
    expect(errs.map((e) => e.message)).toEqual(["from the app sdk"]);
  });

  test("with no SDK installed, the inlined validator is used", () => {
    expect(build()).not.toThrow();
    expect(warnings().some((w) => w.includes("fieldFromANewerSdk"))).toBe(true);
  });

  for (const [name, source] of [
    ["throws on load", 'throw new Error("boom");'],
    ["throws when called", "exports.validateOxyAppManifest = () => { throw new Error('boom'); };"],
    ["has no validateOxyAppManifest", "exports.somethingElse = 1;"],
    ["exports it as a non-function", "exports.validateOxyAppManifest = 3;"],
    ["is missing from the package", null]
  ] as const) {
    test(`an SDK whose manifest export ${name} falls back to the inlined validator`, () => {
      installSdk(source);
      expect(build()).not.toThrow();
      expect(warnings().some((w) => w.includes("fieldFromANewerSdk"))).toBe(true);
    });
  }
});

// `buildStart` looks the app's project up on the Oxy server. Vitest drives Vite
// as a dev server too (`command: "serve"`), so a scaffold's `vitest run` reached
// whatever answered on the default target — a developer's local server.
describe("the dev project lookup", () => {
  const TARGET = "http://127.0.0.1:46200";
  let dir = "";
  let fetchMock: ReturnType<typeof vi.fn>;

  beforeEach(() => {
    dir = mkdtempSync(join(tmpdir(), "oxy-vite-plugin-"));
    writeFileSync(
      join(dir, "oxy-app.json"),
      JSON.stringify({ schemaVersion: 2, slug: "storefront", orgSlug: "local" })
    );
    // A shell that already names the project would skip the lookup for its own reason.
    for (const key of ["OXY_ORG", "OXY_APP", "OXY_PROJECT"]) vi.stubEnv(key, "");
    fetchMock = vi.fn(async () => Response.json({ project_id: "p-1", branch: "main" }));
    vi.stubGlobal("fetch", fetchMock);
    vi.spyOn(console, "log").mockImplementation(() => {});
  });
  afterEach(() => {
    rmSync(dir, { recursive: true, force: true });
    vi.unstubAllEnvs();
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  const startServer = async (mode: string) => {
    const plugin = oxyApp({ devProxyTarget: TARGET });
    (plugin.config as (c: UserConfig, e: ConfigEnv) => UserConfig)(
      { root: dir },
      { command: "serve", mode }
    );
    (plugin.configResolved as (c: ResolvedConfig) => void)({
      command: "serve",
      mode
    } as ResolvedConfig);
    await (plugin.buildStart as () => Promise<void>)();
  };

  test("a test run makes no request", async () => {
    vi.stubEnv("VITEST", "true");
    await startServer("test");
    expect(fetchMock).not.toHaveBeenCalled();
  });

  test("a test run under another --mode makes no request either", async () => {
    vi.stubEnv("VITEST", "true");
    await startServer("staging");
    expect(fetchMock).not.toHaveBeenCalled();
  });

  test("a dev server still resolves the project", async () => {
    vi.stubEnv("VITEST", undefined);
    await startServer("development");
    expect(fetchMock).toHaveBeenCalledWith(`${TARGET}/api/apps/local/storefront/build-config`);
  });
});

// The two halves are separate npm packages, so each can be right by its own
// tests and still not meet: the shim wrote `appSlug` while the SDK read `slug`,
// and every app without a workaround 404ed on its own manifest in `pnpm dev`.
// So this starts a real dev server, runs the page's injected script, and loads
// the manifest with the SDK's own code.
describe("the SDK finds its identity in `pnpm dev`", () => {
  let dir = "";
  let server: ViteDevServer | undefined;

  beforeEach(() => {
    dir = mkdtempSync(join(tmpdir(), "oxy-vite-plugin-"));
    writeFileSync(join(dir, "index.html"), "<html><head></head><body></body></html>");
    writeFileSync(
      join(dir, "oxy-app.json"),
      JSON.stringify({ schemaVersion: 2, slug: "storefront", orgSlug: "local", name: "Storefront" })
    );
    for (const key of ["OXY_ORG", "OXY_APP", "OXY_APP_BASE_PATH"]) vi.stubEnv(key, "");
    vi.stubEnv("OXY_PROJECT", "p-1");
    _resetCustomAppManifestCacheForTest();
  });
  afterEach(async () => {
    await server?.close();
    server = undefined;
    rmSync(dir, { recursive: true, force: true });
    vi.unstubAllEnvs();
    vi.unstubAllGlobals();
  });

  /** Open the app's page, then load the manifest as the SDK does in it. */
  const loadInPage = async () => {
    server = await createServer({
      root: dir,
      configFile: false,
      logLevel: "silent",
      server: { port: 0, host: "127.0.0.1" },
      plugins: [oxyApp()]
    });
    await server.listen();
    const { port } = server.httpServer?.address() as AddressInfo;
    const origin = `http://127.0.0.1:${port}`;
    const html = await (await fetch(`${origin}${server.config.base}`)).text();
    const shim = /<script>(window\.__OXY_APP__ = .*?;)<\/script>/.exec(html)?.[1];
    const page = {} as Window;
    if (shim) runInNewContext(shim, { window: page });
    vi.stubGlobal("window", page);
    const get = globalThis.fetch;
    vi.stubGlobal("fetch", (url: string, init?: RequestInit) => get(`${origin}${url}`, init));
    return loadCustomAppManifest();
  };

  test("under the base the manifest gives", async () => {
    const loaded = await loadInPage();
    expect(loaded).toMatchObject({ orgSlug: "local", appSlug: "storefront", projectId: "p-1" });
    expect(loaded.manifest.name).toBe("Storefront");
  });

  test("under a base of its own", async () => {
    vi.stubEnv("OXY_APP_BASE_PATH", "/");
    expect(await loadInPage()).toMatchObject({ orgSlug: "local", appSlug: "storefront" });
  });

  test("retargeted at another org's app", async () => {
    vi.stubEnv("OXY_ORG", "acme");
    vi.stubEnv("OXY_APP", "shop");
    expect(await loadInPage()).toMatchObject({ orgSlug: "acme", appSlug: "shop" });
  });

  test("with no project resolved, from the manifest at the root", async () => {
    vi.stubEnv("OXY_PROJECT", "");
    vi.stubEnv("VITEST", "true");
    const loaded = await loadInPage();
    expect(loaded.manifest).toMatchObject({ orgSlug: "local", slug: "storefront" });
  });
});

// A catalog app's one build is served by every install under its own base
// (`internal-docs/catalog-apps.md`). The server rewrites the HTML document;
// nothing rewrites a script or a stylesheet, so neither may name an asset by
// the base the build baked. This builds a real app — a lazy route with its own
// stylesheet, a font that stylesheet loads and an image a script imports — and
// reads every emitted file.
describe("a catalog build", () => {
  let dir = "";
  beforeEach(() => {
    dir = mkdtempSync(join(tmpdir(), "oxy-vite-catalog-"));
  });
  afterEach(() => {
    rmSync(dir, { recursive: true, force: true });
  });

  const BAKED = "/customer-apps/oxy/hr/";

  async function buildApp(catalog: boolean): Promise<Record<string, string>> {
    const { build } = await import("vite");
    const { mkdirSync, readdirSync, readFileSync, statSync } = await import("node:fs");
    writeFileSync(
      join(dir, "oxy-app.json"),
      JSON.stringify({ schemaVersion: 2, slug: "hr", orgSlug: "oxy" })
    );
    writeFileSync(
      join(dir, "index.html"),
      '<!doctype html><html><head><title>t</title></head><body><script type="module" src="/main.js"></script></body></html>'
    );
    writeFileSync(join(dir, "main.js"), 'import("./lazy.js").then((m) => m.show());\n');
    writeFileSync(
      join(dir, "lazy.js"),
      'import "./lazy.css";\nimport logo from "./logo.png";\nexport function show() { document.body.dataset.logo = logo; }\n'
    );
    writeFileSync(
      join(dir, "lazy.css"),
      '@font-face { font-family: x; src: url("./font.woff2"); }\nbody { font-family: x; }\n'
    );
    // Bigger than the inline limit, so each is emitted as a file with a URL.
    writeFileSync(join(dir, "font.woff2"), Buffer.alloc(8192, 1));
    writeFileSync(join(dir, "logo.png"), Buffer.alloc(8192, 2));
    mkdirSync(join(dir, "public"), { recursive: true });

    await build({
      root: dir,
      configFile: false,
      logLevel: "silent",
      plugins: [oxyApp({ catalog, injectDevShim: false })]
    });

    const out = join(dir, "out");
    const files: Record<string, string> = {};
    const walk = (at: string) => {
      for (const name of readdirSync(at)) {
        const full = join(at, name);
        if (statSync(full).isDirectory()) walk(full);
        else if (/\.(js|css|html)$/.test(name)) files[full.slice(out.length + 1)] = readFileSync(full, "utf8");
      }
    };
    walk(out);
    return files;
  }

  test("names no asset by the baked base outside the document", async () => {
    const files = await buildApp(true);
    const scripts = Object.entries(files).filter(([name]) => name.endsWith(".js"));
    const sheets = Object.entries(files).filter(([name]) => name.endsWith(".css"));
    expect(scripts.length).toBeGreaterThan(1);
    expect(sheets.length).toBe(1);

    for (const [name, body] of [...scripts, ...sheets]) {
      expect(body, `${name} names the baked base`).not.toContain(BAKED);
    }
    // A script names its assets from the page's runtime identity...
    expect(scripts.some(([, body]) => body.includes("window.__OXY_APP__.basePath"))).toBe(true);
    // ...and the stylesheet its font relative to itself.
    expect(sheets[0][1]).toMatch(/url\("?\.\/font-[^)]*\.woff2"?\)/);
    // The document keeps the baked base: the server rewrites it per install.
    expect(files["index.html"]).toContain(`${BAKED}assets/`);
  });

  test("leaves an ordinary build as it was", async () => {
    const files = await buildApp(false);
    const scripts = Object.entries(files).filter(([name]) => name.endsWith(".js"));
    expect(scripts.some(([, body]) => body.includes("window.__OXY_APP__"))).toBe(false);
    expect(Object.values(files).some((body) => body.includes(BAKED))).toBe(true);
  });
});
