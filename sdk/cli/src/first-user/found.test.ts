/** From what the first users said to what a person reads: the points, the report and the JSON. */

import { existsSync, mkdtempSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { keepAsJson } from "./as-json.js";
import { faultsOf } from "./faults.js";
import type { FirstUse } from "./first-user.js";
import { nameOf, sorted, whereSeen } from "./points.js";
import type { SaidPoint } from "./prompts.js";
import { reportOf } from "./report.js";
import type { Run } from "./run.js";
import { summaryOf, WHAT_IS_REAL } from "./say.js";
import { claimsOf, type Verdict } from "./second-look.js";
import { madeUpRun, text } from "./testing/made-up-run.js";
import { saidPoint, verdict } from "./testing/with-claude.js";

/** A point that is seen at each of `pictures`, on words the page has there. */
const said = (title: string, ...pictures: number[]): SaidPoint =>
  saidPoint({ title, seen: pictures.map((picture) => ({ picture, text: "192", x: 100, y: 100 })) });

/** Two runs with these points, and what the second look made of them. */
function useWith(first: SaidPoint[], second: SaidPoint[], verdicts: Verdict[]): FirstUse {
  const texts = [text("192", 96, 92)];
  const runs = [madeUpRun(1, first, { texts }), madeUpRun(2, second, { texts })];
  return {
    ...sorted(claimsOf(runs), verdicts),
    app: "Order plan",
    job: "Decide what to order.",
    day: "Wednesday, December 2, 2026",
    runs,
    brokeOff: [],
    faults: [],
    gaps: ["no notes"],
    dir: mkdtempSync(join(tmpdir(), "found-")),
    seconds: 90,
    usd: 1.5
  };
}
/** The screen that came of a Save which the app's own code let fail, each time over another item. */
const failed = (run: Run, step: number, item: string): Run["faults"][number] => ({
  what: `save-note answered 500: no item "${item}"`,
  file: "functions/save-note.ts",
  step: run.steps[step - 1] as Run["steps"][number]
});
const titles = (points: Array<{ title: string }>): string[] => points.map(({ title }) => title);

describe("what a person is shown first", () => {
  it("is at most three points: what both runs met, then what matters most", () => {
    const { points, more } = useWith(
      [said("a", 1), said("b", 1), said("c", 3), said("d", 1), said("again", 4)],
      [said("e", 2)],
      [
        verdict("1.1", { matters: 1 }),
        verdict("1.2", { matters: 3 }),
        verdict("1.3", { matters: 1, same_as: "2.1" }),
        verdict("1.4", { matters: 2 }),
        verdict("1.5", { matters: 3, same_as: "1.1" }),
        verdict("2.1", { matters: 1 })
      ]
    );
    expect(titles(points)).toEqual(["Headline of 2.1", "Headline of 1.1", "Headline of 1.2"]);
    expect(titles(more)).toEqual(["Headline of 1.4"]);
    expect(points.slice(0, 2).map((point) => whereSeen(point).map(nameOf))).toEqual([
      ["run 2, step 2", "run 1, step 3"],
      ["run 1, step 1", "run 1, step 4"]
    ]);
  });

  it.each<[string, Partial<Verdict>]>([
    ["the picture does not show it", { on_picture: false }],
    ["only the rows make it so", { cause: "only the made-up rows" }],
    ["the app is right", { cause: "no fault" }]
  ])("is no point when %s, but the true one that was called the same", (_, more) => {
    const { points, leftOut } = useWith(
      [said("a", 1), said("b", 1), said("forgotten", 1)],
      [],
      [verdict("1.1", more), verdict("1.2", { same_as: "1.1" })]
    );
    expect(titles(points)).toEqual(["Headline of 1.2"]);
    expect(leftOut.map(({ title, reason }) => [title, reason])).toEqual([
      ["a", "Reason of 1.1"],
      ["forgotten", "The second look did not get to it."]
    ]);
  });
});

describe("the report", () => {
  const four = [1, 2, 3, 4].map((picture) => said(`said ${picture}`, picture));
  const use = useWith(
    [...four, said("wrong", 1, 9)],
    [],
    [
      ...four.map((_, at) => verdict(`1.${at + 1}`, { matters: 3 - Math.min(at, 2) })),
      verdict("1.5", { cause: "no fault" })
    ]
  );

  it("is one file that asks nobody for anything, and says first who used it, and on what", () => {
    const html = reportOf(use);
    const asked = [...html.matchAll(/(?:src|href)="([^"]*)"/g)].map(([, address]) => address);
    expect(asked.length).toBeGreaterThan(0);
    for (const address of asked) expect(address).toMatch(/^(?:data:|#run-\d-step-\d$)/);
    expect(html).not.toMatch(/https?:\/\//);
    const [head] = html.split('class="points"');
    expect(head).toContain("3 things to look at before the customer does");
    expect(head).toContain("An AI, not a customer");
    expect(head).toContain(WHAT_IS_REAL);
  });

  it("marks the words of each point, on its card and on the whole screen it is from", () => {
    const html = reportOf(use);
    expect(html.match(/<article class="point">/g)).toHaveLength(3);
    const marks = html.match(/<rect class="mark" x="91" y="87" width="34" height="26"\/>/g);
    expect(marks).toHaveLength(6);
    expect(html).toMatch(/id="run-1-step-2"><svg viewBox="0 0 1440 900".*<rect.*reason 2/);
  });

  it("says of all the others why they are not among them", () => {
    const html = reportOf(use);
    expect(html).toMatch(/1 more, true and smaller.*Headline of 1\.4.*step 4.*Reason of 1\.4/);
    expect(html).toMatch(/1 left out after a second look.*wrong.*step 1.*Reason of 1\.5/);
    expect(html).toContain("<li>no notes</li>");
  });

  it("writes what the AI and the app say as words, never as a page", () => {
    const bad = "<img src=x onerror=alert(1)>";
    const html = reportOf({
      ...useWith([said(bad, 1)], [], [verdict("1.1", { headline: bad })]),
      app: bad,
      job: bad,
      gaps: [bad]
    });
    expect(html).not.toContain(bad);
    expect(html).toContain("&lt;img src=x onerror=alert(1)&gt;");
  });
});

describe("what is told first, in the report and in the terminal,", () => {
  const all = useWith([said("a", 1), said("b", 2)], [], [verdict("1.1"), verdict("1.2")]);
  const [one, two] = all.runs as [Run, Run];
  one.faults = [failed(one, 3, "CS-1"), failed(one, 4, "CS-22")];
  two.faults = [failed(two, 1, "CS-3")];
  const faults = faultsOf(all.runs);
  const gaveUp = (run: Run): Run => {
    return { ...run, account: { ...run.account, done: false, result: "Nobody gave me a bill." } };
  };

  it.each<[string, Partial<FirstUse>, RegExp]>([
    [
      "what broke in the app's own code: once, with the reason, the place and the screens",
      { faults },
      /1 call failed in the app's own code.*no item .*CS-1.*functions\/save-note\.ts.*run 1, step 3.*run 2, step 1.*2 things to look at/s
    ],
    [
      "a job that was not always done, and the AI's own words for it",
      { faults, runs: [one, gaveUp(two)] },
      /The job was not always done: 1 of 2 runs gave up.*Nobody gave me a bill\..*1 call failed/s
    ],
    ["a job not done", { runs: [gaveUp(one)] }, /The job was not done: the run gave up/],
    ["that nothing stood in the way", { points: [] }, /Nothing stood in the way/],
    ["that nobody checked", { unchecked: "late" }, /2 things that the AI said, and nobody checked/]
  ])("is %s", (_, more, words) => {
    const use = { ...all, ...more };
    expect(reportOf(use).split('class="points"')[0]).toMatch(words);
    expect(summaryOf(use)).toMatch(words);
  });

  it("calls none of the others true either when nobody checked them", () => {
    const html = reportOf({ ...all, unchecked: "it was late", more: all.points });
    expect(html).toMatch(/No second look: it was late\..*2 more that the AI said, and nobody/s);
    expect(html).not.toContain("true and smaller");
  });
});

it("a program finds the picture of every point, the ones left out included", () => {
  const use = useWith(
    [said("a", 2, 4), said("b", 3)],
    [said("c", 1)],
    [verdict("1.1"), verdict("1.2", { cause: "no fault" }), verdict("2.1", { same_as: "1.1" })]
  );
  const [run] = use.runs as [Run];
  run.faults = [failed(run, 3, "CS-1")];
  keepAsJson({ ...use, faults: faultsOf([run]) });
  const found = JSON.parse(readFileSync(join(use.dir, "found.json"), "utf8"));
  expect(Object.keys(found).slice(0, 3)).toEqual(["data", "faults", "points"]);
  expect(found).toMatchObject({
    data: WHAT_IS_REAL,
    faults: [{ file: "functions/save-note.ts", seen: [{ run: 1, step: 3 }] }],
    points: [{ title: "Headline of 1.1", said: [{ run: 1 }, { run: 2 }] }],
    leftOut: [{ title: "b", reason: "Reason of 1.2" }],
    runs: [{ number: 1, screen: "desk", steps: 4, done: true }, { number: 2 }],
    gaps: ["no notes"]
  });
  const seen = [...found.points, ...found.leftOut]
    .flatMap((point) => point.said)
    .concat(found.faults)
    .flatMap((one) => one.seen);
  expect(seen.map(({ step }) => step)).toEqual([2, 4, 1, 3, 3]);
  expect(seen.every(({ picture }) => existsSync(picture))).toBe(true);
  expect(readFileSync(seen[0].picture, "utf8")).toBe("png 2");
});
