/**
 * An app opened before and after its upgrade in a REAL Chromium. The stand-in
 * is told which screens are blank; here the page has to say so itself.
 *
 * OPT-IN, and local only, like `checks/browser-confine.real.test.ts`:
 *
 *   OXY_CHECKS_REAL_CHROMIUM=<path to chrome-headless-shell or Chrome> \
 *     pnpm exec vitest run src/sdk-upgrade/open-app.real.test.ts
 */

import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { loadChromium, type PwChromium } from "../checks/playwright.js";
import { openApp } from "./open-app.js";

const EXECUTABLE = process.env.OXY_CHECKS_REAL_CHROMIUM;
const WEB_APP = resolve(fileURLToPath(new URL("../../../../web-app", import.meta.url)));

async function realChromium(): Promise<PwChromium> {
  const chromium = await loadChromium(process.env.OXY_CHECKS_PLAYWRIGHT_FROM ?? WEB_APP);
  return {
    launch: (options) =>
      (chromium.launch as (o: unknown) => ReturnType<PwChromium["launch"]>)({
        ...options,
        executablePath: EXECUTABLE
      })
  };
}

/** An app that draws its screens by address, reads data, and shows the time. */
const DRAWS = `
  const at = location.pathname.split("/store/")[1];
  const root = document.getElementById("root");
  root.innerHTML = "<nav><a href='/customer-apps/acme/store/stores'>Stores</a></nav><h1>" +
    (at || "home") + "</h1><p>" + new Date().toISOString().slice(0, 16) + "</p><p id=rows>…</p>";
  fetch("/api/projects/" + window.__OXY_APP__.projectId + "/query", { method: "POST", body: "{}" })
    .then((r) => { document.getElementById("rows").textContent = "no data: " + r.status; });`;

let dir: string;
beforeEach(() => {
  dir = mkdtempSync(join(tmpdir(), "oxyc-open-real-"));
});
afterEach(() => rmSync(dir, { recursive: true, force: true }));

async function open(before: string, now: string) {
  for (const [name, script] of Object.entries({ before, now })) {
    mkdirSync(join(dir, name));
    writeFileSync(join(dir, name, "app.js"), script);
    writeFileSync(
      join(dir, name, "index.html"),
      `<!doctype html><html><head><style>html,body,#root{height:100%;margin:0}</style></head>
<body><div id="root"></div><script src="/customer-apps/acme/store/app.js"></script></body></html>`
    );
  }
  return openApp({
    app: "acme/store",
    now: join(dir, "now"),
    before: join(dir, "before"),
    declared: undefined,
    pictures: join(dir, "pictures"),
    log: join(dir, "open.log"),
    opener: { load: realChromium }
  });
}

describe.skipIf(!EXECUTABLE)("an app in a real Chromium", { timeout: 60_000 }, () => {
  it("shows the same screens for the same code, its data refused", async () => {
    const { problems, screens } = await open(DRAWS, DRAWS);
    expect(problems).toEqual([]);
    expect(screens).toEqual({
      opened: 2,
      not_opened: 0,
      compared: true,
      changed: [],
      unjudged: []
    });
    expect(readFileSync(join(dir, "open.log"), "utf8").trim().split("\n")).toHaveLength(4);
  });

  it("finds a build whose script throws before it draws", async () => {
    const { problems } = await open(DRAWS, `throw new TypeError("gone");${DRAWS}`);
    expect(problems).toEqual([
      "drew nothing (/ at desk width, and 1 more)",
      "TypeError: gone (/ at desk width, and 1 more)"
    ]);
  });

  it("keeps the pictures of a screen that was moved around", async () => {
    const moved = `${DRAWS}; if (at === "stores") root.style.paddingTop = "80px";`;
    const { problems, screens } = await open(DRAWS, moved);
    expect(problems).toEqual([]);
    expect(screens.changed.map(({ screen, viewport }) => `${screen} ${viewport}`)).toEqual([
      "/stores desk",
      "/stores phone"
    ]);
    const png = readFileSync(screens.changed[0]?.diff ?? "");
    expect(png.subarray(1, 4).toString()).toBe("PNG");
  });
});
