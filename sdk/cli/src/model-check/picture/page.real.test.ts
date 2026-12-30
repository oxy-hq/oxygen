/**
 * The picture opened in a REAL browser: everything is drawn, a press lights one
 * path, and it fits a phone.
 *
 * OPT-IN, and local only, like `local-app/pages.real.test.ts`:
 *
 *   OXY_CHECKS_REAL_CHROMIUM=1 pnpm exec vitest run src/model-check/picture/page.real.test.ts
 */

import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import type { Page } from "playwright-core";
import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";
import { DESK, newPage, PHONE, type Viewport, withBrowser } from "../../local-app/pages.js";
import { checkOf, instead } from "../made-up.js";
import { pictureOf } from "./draw.js";
import { writePicture } from "./page.js";

process.env.OXYC_QUIET = "1";

describe.skipIf(!process.env.OXY_CHECKS_REAL_CHROMIUM)("the picture in a browser", () => {
  let url = "";
  const dir = mkdtempSync(join(tmpdir(), "model-picture-real-"));

  beforeAll(async () => {
    const check = await checkOf({
      "semantics/views/stock_on_hand.view.yml": instead("- name: units_on_hand", "- name: on_hand"),
      "semantics/views/item_sales.view.yml": instead("expr: units\n", "expr: units - returned\n"),
      "semantics/views/items.view.yml": instead("type: average", "type: max")
    });
    vi.stubEnv("OXYC_CACHE_DIR", dir);
    url = pathToFileURL(writePicture(pictureOf(check), "/made/up/shop")).href;
  });
  afterAll(() => vi.unstubAllEnvs());

  const look = (viewport: Viewport, at: (page: Page) => Promise<void>): Promise<void> =>
    withBrowser({ dir }, async (browser) => {
      const page = await newPage(browser, { viewport });
      const faults: string[] = [];
      page.on("pageerror", (error) => faults.push(String(error)));
      page.on("console", (message) => {
        if (message.type() === "error") faults.push(message.text());
      });
      await page.goto(url);
      await at(page);
      expect(faults).toEqual([]);
    });

  const litIn = (page: Page): Promise<string[]> =>
    page.locator(".node[data-lit]").evaluateAll((nodes) => nodes.map((node) => node.textContent));

  it("draws what hangs together, lights one path at a press, and lets go of it", async () => {
    await look(DESK, async (page) => {
      expect(await page.locator("h1").textContent()).toBe("Order plan will fail");
      // Two causes with a field each, and three fields on one screen.
      expect(await page.locator(".lines path[d]").count()).toBe(5);
      const field = page.getByRole("button", { name: "units_sold" }).last();
      await field.click();
      const lit = (await litIn(page)).join(" ");
      expect(lit).toContain("units_sold");
      expect(lit).toContain("main.js");
      expect(lit).not.toContain("unit_cost");
      expect(await field.getAttribute("aria-pressed")).toBe("true");
      await page.keyboard.press("Escape");
      await page.mouse.move(1, 1);
      expect(await litIn(page)).toEqual([]);
    });
  });

  it("stands one below the other on a phone, with nothing to the side", async () => {
    await look(PHONE, async (page) => {
      // Not `innerWidth`: a phone shows a page that is too wide smaller, and calls that its width.
      const wide = await page.evaluate("document.documentElement.scrollWidth");
      expect(wide).toBe(PHONE.width);
      const lefts = await page
        .locator(".column")
        .evaluateAll((columns) => columns.map((column) => column.getBoundingClientRect().left));
      expect(new Set(lefts).size).toBe(1);
    });
  });
});
