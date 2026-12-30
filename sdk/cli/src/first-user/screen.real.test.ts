/**
 * The moves of a first user on a page of our own, in a REAL browser: what it is
 * shown, and what it is told where a picture says nothing.
 *
 *   OXY_CHECKS_REAL_CHROMIUM=1 pnpm exec vitest run src/first-user
 */

import { describe, expect, it } from "vitest";
import { DESK, newPage, type Page, withBrowser } from "../local-app/pages.js";
import { BUSY_MACHINE } from "../testing/own-app.js";
import type { Given } from "./moves.js";
import { openScreen, type Screen } from "./screen.js";

/** Each thing stands at a place of its own, so that a test can press it. */
const at = (x: number, y: number) => `position:absolute;left:${x}px;top:${y}px`;
const PAGE = `<!doctype html><body style="margin:0;height:3000px;font:16px sans-serif">
<p style="${at(20, 0)}">Order <b>1,332</b> of these</p>
<select aria-label="Supplier" style="${at(20, 60)}"><option>All</option><option>Harbor Metals</option><option disabled>None</option></select>
<label style="${at(20, 100)}">Day <input type="date"></label>
<input placeholder="Search" value="old" style="${at(20, 140)}">
<button style="${at(20, 180)}" onclick="alert('Saved')">Save</button>
<a style="${at(20, 220)}" href="about:blank" target="_blank">Help</a>
<a style="${at(20, 260)}" href="data:text/plain,a" download="plan.csv">Export</a>
<input type="file" style="${at(20, 300)}">
<a style="${at(20, 340)}" href="http://127.0.0.1:47999/">Another server</a>
<div id="chart" style="${at(300, 60)};width:200px;height:40px" onpointerover="this.textContent = 'Lands on May 3'">chart</div>
<p style="${at(20, 1200)}">Further down</p>
</body>`;

type Move = (name: string, given?: Given) => Promise<string>;

/** Open the page, and hand a test its moves: each gives back the words beside the picture. */
const onScreen = (
  work: (move: Move, page: Page, screen: Screen) => Promise<void>,
  mostMoves = 30
): Promise<void> =>
  withBrowser({ dir: process.cwd() }, async (browser) => {
    const page = await newPage(browser);
    await page.setContent(PAGE);
    const screen = await openScreen(page, { viewport: DESK, mostMoves });
    await work(async (name, given = {}) => (await screen.move(name, given)).words, page, screen);
  });

const REAL = {
  skip: !process.env.OXY_CHECKS_REAL_CHROMIUM,
  timeout: BUSY_MACHINE.testTimeout
};

describe("a first user's hands", REAL, () => {
  it("are told what the machine opens beside the page", async () => {
    await onScreen(async (move, page) => {
      expect(await move("press", { x: 40, y: 70 })).toBe(
        'This is picture 2. A list of 2 opens: "All", "Harbor Metals". Pick one with choose.'
      );
      expect(await move("choose", { option: "Copper" })).toMatch(/"Copper" cannot be picked/);
      await move("choose", { option: "Harbor Metals" });
      expect(await page.locator("select").inputValue()).toBe("Harbor Metals");
      expect(await move("press", { x: 30, y: 110 })).toMatch(/A calendar opens/);
      await move("choose", { option: "2026-01-31" });
      expect(await page.locator("[type=date]").inputValue()).toBe("2026-01-31");
      expect(await move("press", { x: 40, y: 190 })).toMatch(/A box opens: "Saved" You press OK/);
      expect(await move("press", { x: 30, y: 228 })).toMatch(/A new tab opens/);
      expect(await move("press", { x: 30, y: 268 })).toMatch(/saved on your machine: plan\.csv/);
      expect(await move("press", { x: 40, y: 310 })).toMatch(/pick a file/);
    });
  });

  it("type over what a field had, point without a press, and never leave the app", async () => {
    await onScreen(async (move, page, screen) => {
      // Asked for at once, and done one after the other.
      await Promise.all([
        screen.move("press", { x: 40, y: 150 }),
        screen.move("type", { text: "tray" })
      ]);
      expect(await page.locator("[placeholder=Search]").inputValue()).toBe("tray");
      await move("point_at", { x: 400, y: 80 });
      expect(await page.locator("#chart").textContent()).toBe("Lands on May 3");
      expect(await move("back")).toMatch(/has no earlier page here\. You stay where you are\./);
      expect(await page.locator("p").count()).toBe(2);
      const asked = page.waitForEvent("requestfailed");
      await move("press", { x: 30, y: 348 });
      // Not asked at all: one that is asked and is not there says "refused".
      expect((await asked).failure()?.errorText).toBe("net::ERR_FAILED");
    });
  });

  it("leave a step with its picture, its place and the words that were there", async () => {
    await onScreen(async (move, _page, { steps }) => {
      await move("press", { x: 700, y: 350, why: "to understand" });
      await move("scroll", { x: 700, y: 400, direction: "down", pixels: 900 });
      const [opened, pressed, scrolled] = steps;
      expect(pressed).toMatchObject({ n: 2, place: [700, 350], why: "to understand" });
      const words = (step = opened) => step?.look.texts.map(({ text }) => text);
      expect(words()).toEqual(
        expect.arrayContaining(["Order 1,332 of these", "1,332", "of these", "All", "old", "Save"])
      );
      expect(words()).not.toContain("Further down");
      expect(words(scrolled)).toContain("Further down");
      expect(scrolled?.look.png.equals(opened?.look.png as Buffer)).toBe(false);
    });
  });

  it("stop when the time is up, and get no picture then", async () => {
    await onScreen(async (move, _page, screen) => {
      await move("look");
      await move("look");
      expect(await screen.move("look", {})).toEqual({
        words: "The time is up: the app is closed. Now write down what happened."
      });
      expect(screen.steps).toHaveLength(3);
    }, 2);
  });
});
