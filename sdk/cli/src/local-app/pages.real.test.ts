/**
 * The browser every command opens an app in, a REAL one: a page finds no host
 * in it but this machine.
 *
 * OPT-IN, and local only, like `checks/browser-confine.real.test.ts`:
 *
 *   OXY_CHECKS_REAL_CHROMIUM=1 pnpm exec vitest run src/local-app/pages.real.test.ts
 */

import { expect, it, onTestFinished } from "vitest";
import { BUSY_MACHINE } from "../testing/own-app.js";
import { andSettle, newPage, openAt, withBrowser } from "./pages.js";
import { onThisMachine } from "./serve.js";

const REAL = { skip: !process.env.OXY_CHECKS_REAL_CHROMIUM, timeout: BUSY_MACHINE.testTimeout };

it("a page reaches no host by its name", REAL, async () => {
  const { origin, close } = await onThisMachine((_request, response) => response.end());
  onTestFinished(close);
  await withBrowser({ dir: process.cwd() }, async (browser) => {
    const page = await newPage(browser);
    const askedAt = (address: string) =>
      page.evaluate(
        `fetch("${address}", { mode: "no-cors" }).then(() => "answered", () => "not found")`
      );
    expect(await askedAt(origin)).toBe("answered");
    expect(await askedAt(origin.replace("127.0.0.1", "localhost"))).toBe("not found");
  });
});

it("a page that never answers is given up, also while something is done on it", REAL, async () => {
  await withBrowser({ dir: process.cwd() }, async (browser) => {
    const page = await newPage(browser);
    const act = () => page.evaluate("new Promise(() => {})");
    await expect(andSettle(page, act, { longestMs: 50 })).rejects.toThrow(/never answers/);
  });
});

it("a screen begins on a page loaded for it, also where only its # differs", REAL, async () => {
  const at = "data:text/html,<body><script>document.body.append(location.hash)</script>";
  await withBrowser({ dir: process.cwd() }, async (browser) => {
    const page = await newPage(browser);
    for (const screen of ["#/rice", "#/beans"]) {
      await openAt(page, at + screen);
      expect(await page.innerText("body")).toBe(screen);
    }
  });
});
