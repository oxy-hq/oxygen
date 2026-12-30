import { beforeEach, expect, it } from "vitest";
import { WHAT_IS_REAL } from "../first-user/say.js";
import { NOT_TOLD_APART, notOpened, screenLines, whatIsMissing } from "./say.js";
import type { Screen } from "./shots.js";

beforeEach(() => {
  process.env.NO_COLOR = "1";
});

it("of what could not be made up, five lines are shown and the rest is counted", () => {
  const missing = whatIsMissing(["a", "b", "c", "d", "e", "f", "g"]);
  expect(missing).toHaveLength(6);
  expect(missing.slice(4)).toEqual(["could not be made up: e", "… and 2 more like that"]);
});

it("both commands say that names out of the data model's samples are real", () => {
  for (const said of [NOT_TOLD_APART, WHAT_IS_REAL]) {
    expect(said).toMatch(/own code (or|and) the data model's samples hold is real/);
  }
});

let sent = 0;
const screen = (path: string, ...problems: string[]): Screen => ({
  path,
  problems: new Set(problems),
  // Every run sends something else.
  besides: new Set([1, 2].map(() => `plan would have called ctx.fetch ({"run":${++sent}})`)),
  shut: 0
});

it("a reason is written out on the first screen that has it, and named on the others", () => {
  const said = new Set<string>();
  expect(screenLines(screen("/"), said)).toEqual([
    "  ✓ /",
    '      · plan would have called ctx.fetch ({"run":2})'
  ]);
  expect(screenLines(screen("/orders", "save answered 500: no such table"), said)).toEqual([
    "  ✗ /orders",
    "      save answered 500: no such table"
  ]);
  expect(screenLines(screen("/stock", "save answered 500: no such table"), said)).toEqual([
    "  ✗ /stock",
    "      save answered 500, as before"
  ]);
});

it("what only a press shows was not opened, and that is said, where there is most of it first", () => {
  const screens = [2, 0, 11, 1, 3].map((shut, i) => ({ ...screen(`/${i}`), shut }));
  const pictures = { screens, distinct: 10, alike: 0, left: 4 };
  expect(notOpened(pictures)).toEqual([
    "4 more it links to were not opened",
    "not opened: 11 parts behind a tab, a menu, a fold, a row, a list or a next page on /2, 3 parts on /4, 2 parts on /0 and 1 more. `oxyc demo --press` presses a few of each kind"
  ]);
  expect(notOpened({ ...pictures, screens: [screen("/")], left: 0 })).toEqual([]);
});
