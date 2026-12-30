/**
 * What the report shows and what a press on it does, in a REAL browser.
 *
 * OPT-IN, and local only, like `compare.real.test.ts`:
 *
 *   OXY_CHECKS_REAL_CHROMIUM=1 pnpm exec vitest run src/compare/report.real.test.ts
 */

import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, expect, it, vi } from "vitest";
import { DESK, newPage, type Page, PHONE, withBrowser } from "../local-app/pages.js";
import { CORNER_SHOP } from "../testing/corner-shop.js";
import { BUSY_MACHINE } from "../testing/own-app.js";
import { writeReport } from "./report.js";
import type { Entry, ReportData } from "./shapes.js";

vi.setConfig(BUSY_MACHINE);

/** A picture of nothing that is taller than any window. */
const pictureOf = (height: number) => {
  const picture = `<svg xmlns="http://www.w3.org/2000/svg" width="1440" height="${height}"/>`;
  return { url: `data:image/svg+xml,${encodeURIComponent(picture)}`, width: 1440, height };
};
const BOTH = [pictureOf(4000), pictureOf(7000)] as const;

/** The new version has more rows above what moved. */
const entry = (where: string, move: string, view: number, top: number): Entry => {
  const boxAt = (y: number) => [600, y, 90, 18] as const;
  return { where, move, view, boxes: [boxAt(top), boxAt(top + 3000)] };
};
const FIRST = entry("CS-1001", "1,512 → 1,308", 0, 3600);
const SECOND = entry("CS-1002", "300 → 240", 1, 3800);
const LAST = entry("CS-1003", "90 → 80", 0, 9000);

const PLAN: ReportData = {
  app: "Order plan",
  above: [],
  versions: ["main (1a2b3c4)", "what is in this folder"],
  screens: [
    {
      label: "Order plan",
      detail: "2",
      views: [
        { label: "As it opens", pictures: BOTH, marks: [FIRST.boxes, LAST.boxes] },
        { label: "China", pictures: BOTH, marks: [SECOND.boxes] }
      ],
      lines: [{ title: "Order qty", detail: "3 of 42 lower", entries: [FIRST, SECOND, LAST] }],
      trouble: []
    }
  ],
  same: [["The same words and numbers", ["Notes (9 numbers)"]]],
  notes: []
};

const onReport = <T>(
  data: ReportData,
  act: (page: Page) => Promise<T>,
  viewport = DESK
): Promise<T> =>
  withBrowser({ dir: CORNER_SHOP }, async (browser) => {
    const file = writeReport(data, mkdtempSync(join(tmpdir(), "oxyc-report-")), "report");
    const page = await newPage(browser, { viewport });
    await page.goto(`file://${file}`);
    return act(page);
  });

/** How far down on each picture the picked place is marked, where that can be seen without a scroll. */
async function markedAt(page: Page): Promise<number[]> {
  const boxesOf = async (selector: string) =>
    Promise.all((await page.locator(selector).all()).map((one) => one.boundingBox()));
  const [window] = await boxesOf(".whole");
  const pictures = await boxesOf(".picture img");
  return (await boxesOf(".mark.picked")).map((mark, at) => {
    const picture = pictures[at];
    if (!window || !mark || !picture) return -1;
    const isInSight = mark.y >= window.y && mark.y + 9 <= window.y + window.height;
    return isInSight ? Math.round(((mark.y - picture.y) / picture.width) * 144) * 10 : -1;
  });
}

describe.skipIf(!process.env.OXY_CHECKS_REAL_CHROMIUM)("the report in a browser", () => {
  it("opens at the first thing that differs, however far down that is on both pictures", async () => {
    await onReport(PLAN, async (page) => {
      expect(await markedAt(page)).toEqual([3600, 6600]);
      expect(await page.locator(".close img").count()).toBe(2);
    });
  });

  it("leads from a line to its place, in the view that has it, and from a place to its line", async () => {
    await onReport(PLAN, async (page) => {
      const pickedIn = (part: string) => page.locator(`${part} [aria-pressed=true]`);
      await page.getByRole("button", { name: "CS-1002" }).click();
      expect(await markedAt(page)).toEqual([3800, 6800]);
      expect(await pickedIn(".stage").textContent()).toBe("China1");
      await page.getByRole("button", { name: "As it opens" }).click();
      expect(await pickedIn(".list").count()).toBe(0);
      await page.locator(".mark").first().click();
      expect(await pickedIn(".list").textContent()).toBe("CS-10011,512 → 1,308");
    });
  });

  it("says so when a place is further down than the pictures go", async () => {
    await onReport(PLAN, async (page) => {
      await page.getByRole("button", { name: "CS-1003" }).click();
      expect(await page.locator(".close").textContent()).toBe(
        "Further down than the picture goes".repeat(2)
      );
      expect(await page.locator(".mark").count()).toBe(2);
    });
  });

  it("fits a phone, and opens at its title there", async () => {
    const read = (page: Page) =>
      page.evaluate<number[]>("[document.documentElement.scrollWidth, scrollY]");
    expect(await onReport(PLAN, read, PHONE)).toEqual([PHONE.width, 0]);
  });

  it("says at which error a screen stops, though nothing on it differs", async () => {
    const stops = "The new version stops at an error: no prices";
    const [plan] = PLAN.screens;
    const screens = plan ? [{ ...plan, views: [], lines: [], trouble: [stops] }] : [];
    await onReport({ ...PLAN, screens }, async (page) => {
      expect(await page.locator(".list .trouble").textContent()).toBe(stops);
    });
  });

  it("says so when nothing moved, and shows no pictures", async () => {
    await onReport({ ...PLAN, screens: [] }, async (page) => {
      expect(await page.locator("main > .none").textContent()).toBe("No number moved");
      expect(await page.locator("img").count()).toBe(0);
    });
  });
});
