/**
 * A whole first use of the made-up shop, in a REAL browser and on real made-up
 * data, with a stand-in for Claude Code: the moves go over the screen's own
 * address, and the report is opened and played.
 *
 *   OXY_CHECKS_REAL_CHROMIUM=1 pnpm exec vitest run src/first-user
 */

import { existsSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join, sep } from "node:path";
import { pathToFileURL } from "node:url";
import { beforeAll, describe, expect, it, vi } from "vitest";
import type { LocalApp } from "../local-app/app.js";
import { buildHere } from "../local-app/build.js";
import { newPage, withBrowser } from "../local-app/pages.js";
import { copyOfShop, withBundler } from "../testing/corner-shop.js";
import { BUSY_MACHINE } from "../testing/own-app.js";
import { type FirstUse, firstUse } from "./first-user.js";
import { account, type Plan, saidPoint, verdict, withClaude } from "./testing/with-claude.js";

process.env.OXYC_QUIET = "1";
vi.setConfig(BUSY_MACHINE);

const NOTES = { text: "Notes", x: 115, y: 26 };

/** Looks at the plan, goes to the notes and back, and says two things. */
const user: Plan["user"] = {
  moves: [
    ["press", NOTES],
    ["scroll", { x: 200, y: 200, direction: "down", pixels: 300 }],
    ["back"]
  ],
  answer: account([
    saidPoint({ seen: [{ picture: 1, ...NOTES }] }),
    saidPoint({ seen: [{ picture: 3, ...NOTES }] })
  ])
};
const checker = {
  answer: {
    verdicts: [
      verdict("1.1", { same_as: "2.1" }),
      verdict("1.2", { cause: "only the made-up rows" }),
      verdict("2.1"),
      verdict("2.2", { matters: 1 })
    ]
  }
};

describe.skipIf(!process.env.OXY_CHECKS_REAL_CHROMIUM)("a first use of the made-up shop", () => {
  let app: LocalApp;
  beforeAll(() => {
    app = buildHere(copyOfShop());
  });
  const use = (more: Partial<Parameters<typeof firstUse>[0]> = {}): Promise<FirstUse> =>
    firstUse({ app, job: "Decide what to order.", runs: 2, ...more });

  it("is made at a desk and on a phone, and ends in a report that can be played", async () => {
    const heard = withClaude({ user, checker });
    const { points, leftOut, runs, dir, usd } = await use();
    expect(runs.map(({ viewport, steps }) => [viewport.name, steps.length])).toEqual([
      ["desk", 4],
      ["phone", 4]
    ]);
    expect(points.map(({ title }) => title)).toEqual(["Headline of 2.1", "Headline of 2.2"]);
    expect(points[0]?.shown[0]?.mark.isThere).toBe(true);
    expect(leftOut).toHaveLength(1);
    expect(usd).toBe(1.5);
    const [first, , second] = heard();
    expect(first?.answers.at(-1)).toEqual(["image", "This is picture 4."]);
    expect(first?.content[1]?.text).toContain("There is no file and no photo on this machine.");
    expect(second?.args).not.toContain("--allowedTools");
    // Whoever stops the second look has the report all the same.
    expect(second?.reports).toContain(join(...dir.split(sep).slice(-2), "index.html"));

    await withBrowser({ dir: app.dir }, async (browser) => {
      const page = await newPage(browser);
      const errors: string[] = [];
      page.on("pageerror", ({ message }) => errors.push(message));
      await page.goto(pathToFileURL(join(dir, "index.html")).href);
      const isInView = (step: string) =>
        page.waitForFunction(
          `(() => { const { left, right, top } = document.getElementById("${step}").getBoundingClientRect();
            const film = document.getElementById("${step}").parentElement.getBoundingClientRect();
            return Math.abs(left - film.left) < 2 && Math.abs(right - film.right) < 2 && top < innerHeight; })()`
        );
      await isInView("run-1-step-1");
      const play = page.locator(".play").first();
      await play.click();
      await isInView("run-1-step-2");
      await isInView("run-1-step-4");
      await page.waitForFunction("document.querySelector('.play').textContent === 'Play'");
      await page.locator(".points a[href='#run-2-step-3']").last().click();
      await isInView("run-2-step-3");
      expect(errors).toEqual([]);
    });
  });

  it("tells a Save that its own code lets fail as a fact, and no gap of the rows", async () => {
    const dir = withBundler(copyOfShop());
    const save = join(dir, "functions", "save-note.ts");
    const code = readFileSync(save, "utf8").replace("::text::numeric", "");
    writeFileSync(save, code.replace("String(priority ?? 1)", "priority ?? 1"));
    const moves: NonNullable<Plan["user"]>["moves"] = [
      ["press", NOTES],
      ["press", { x: 80, y: 124 }],
      ["type", { text: "Call the supplier" }],
      ["press", { x: 205, y: 124 }]
    ];
    const heard = withClaude({ user: { moves, answer: account([saidPoint()]) }, checker });
    const { faults, gaps } = await use({ app: buildHere(dir), runs: 1 });
    expect(faults).toMatchObject([{ file: "functions/save-note.ts", seen: [{ step: { n: 5 } }] }]);
    expect(faults[0]?.what).toMatch(/^save-note failed: .*cannot bind/);
    expect(gaps.join()).not.toContain("save-note");
    const told = JSON.stringify(heard()[1]?.content);
    expect(told).toContain(`not for want of a row:\\n- ${faults[0]?.what}`);
  });

  it("counts with the run that is left when another one breaks off, and with what that cost", async () => {
    withClaude({ user, onPhone: {}, checker });
    const { runs, points, brokeOff, usd } = await use();
    expect([runs.length, points.length, usd]).toEqual([1, 1, 1.5]);
    expect(brokeOff).toEqual(["Run 2, phone, broke off: Claude gave no answer: nothing to say"]);
  });

  it("shows the points as they were said when there was no second look, and says so", async () => {
    withClaude({ user, checker: {} });
    const { points, unchecked, usd } = await use({ runs: 1 });
    expect([unchecked, usd]).toEqual(["Claude gave no answer: nothing to say", 1]);
    expect(points.map(({ title }) => title)).toEqual(Array(2).fill("Two totals that do not agree"));
  });

  it("asks for no second look when nothing was said, and says why when no run ended", async () => {
    const heard = withClaude({ user: { answer: account() } });
    const { points, runs, unchecked } = await use({ runs: 1, screen: "phone" });
    expect(runs.map(({ viewport }) => viewport.name)).toEqual(["phone"]);
    expect([points, unchecked]).toEqual([[], undefined]);
    expect(heard()).toHaveLength(1);
    withClaude({ user: {} });
    const warned = vi.spyOn(process.stderr, "write").mockReturnValue(true);
    await expect(use()).rejects.toThrow("Claude gave no answer: nothing to say");
    expect(warned.mock.calls.join("")).toContain("what they did cost $1.00");
  });

  it("is not begun when the app gets no data at all", async () => {
    const heard = withClaude({ user });
    const alone = buildHere(copyOfShop());
    rmSync(join(alone.workspace as string, "semantics"), { recursive: true });
    await expect(use({ app: alone })).rejects.toThrow(/got no made-up data/);
    expect(heard()).toEqual([]);
    expect(existsSync(alone.built)).toBe(true);
  });
});
