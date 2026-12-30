/**
 * The made-up shop's order plan against a changed copy of itself, in a real
 * repository and a REAL browser.
 *
 * OPT-IN, and local only, like `checks/browser-confine.real.test.ts`:
 *
 *   OXY_CHECKS_REAL_CHROMIUM=1 pnpm exec vitest run src/compare/compare.real.test.ts
 */

import { spawnSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { beforeAll, describe, expect, it, vi } from "vitest";
import { copyOfShop, shopAnswers } from "../testing/corner-shop.js";
import { BUSY_MACHINE } from "../testing/own-app.js";
import { compareVersions, isUnchanged } from "./compare.js";

vi.setConfig(BUSY_MACHINE);

process.env.OXYC_QUIET = "1";

describe.skipIf(!process.env.OXY_CHECKS_REAL_CHROMIUM)("comparing two versions of an app", () => {
  let dir: string;
  /** The days it was when the shop was asked for something. */
  const days = new Set<string>();
  const shop = async () => ({
    answer: (...call: Parameters<typeof shopAnswers>) => {
      days.add(new Date().toISOString().slice(0, 10));
      return shopAnswers(...call);
    },
    gaps: () => [],
    close: async () => undefined
  });
  const git = (...args: string[]) => {
    const who = ["-c", "user.name=Test", "-c", "user.email=test@example.com"];
    return spawnSync("git", [...who, ...args], { cwd: dir, encoding: "utf8" }).stdout;
  };
  const change = (file: string, text: string, other: string): void => {
    const code = readFileSync(join(dir, file), "utf8");
    expect(code).toContain(text);
    writeFileSync(join(dir, file), code.replace(text, other));
  };

  beforeAll(() => {
    dir = copyOfShop();
    git("init", "-qb", "main");
    git("add", "-A");
    git("commit", "-qm", "the shop as it is");
  });

  it("finds nothing between a version and itself, on the day it is told, and leaves the checkout alone", async () => {
    const clock = Date.UTC(2031, 4, 6, 18);
    const { comparison } = await compareVersions(
      { dir, before: "HEAD", after: "HEAD", clock },
      shop
    );
    expect(isUnchanged(comparison)).toBe(true);
    expect(comparison.screens.map(({ numbers }) => numbers.compared)).toEqual([10, 0]);
    expect(git("status", "--porcelain")).toBe("");
    expect([...days]).toEqual(["2031-05-06"]);
    expect(new Date().getFullYear()).not.toBe(2031);
  });

  it("names the columns a changed rule moves, the one with another name, and the new screen", async () => {
    change("page/rule.js", "COVER_DAYS = 30", "COVER_DAYS = 45");
    change("page/main.js", '["Item", ', '["Item code", ');
    const link = 'make("a", { href: app.basePath }, "Order plan")';
    change(
      "page/main.js",
      link,
      `${link}, make("a", { href: app.basePath + "suppliers" }, "Suppliers")`
    );
    change(
      "page/main.js",
      ": orderPlan())",
      ': screen ? [make("h1", {}, "Who we buy from")] : orderPlan())'
    );
    // The platform's own question, which the shop knows nothing of.
    change("page/main.js", "const app", 'fetch("/api/work");\nconst app');
    const { screens, newScreens, goneScreens, above } = (await compareVersions({ dir }, shop))
      .comparison;
    expect([newScreens, goneScreens, above]).toEqual([["Suppliers"], [], []]);
    const [plan] = screens;
    expect(plan?.label).toBe("Order plan");
    const numbers = plan?.changes.filter(({ kind }) => kind === "number") ?? [];
    expect(numbers.map(({ name }) => name)).toEqual(["Order qty", "Est. cost", "To order"]);
    // 3 a day for 20 + 30 days, 20 more to be safe, 100 there: 70 are short, 6 packs of 12.
    // For 20 + 45 days 115 are short, 10 packs.
    expect(numbers[0]?.found[0]).toMatchObject({
      where: "CS-1001",
      before: "72",
      after: "120"
    });
    expect(plan?.changes.find(({ kind }) => kind === "column")?.found).toMatchObject([
      { before: "Item", after: "Item code" }
    ]);
  });
});
