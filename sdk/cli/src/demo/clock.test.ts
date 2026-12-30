import { runInNewContext } from "node:vm";
import { expect, it } from "vitest";
import { clockScript, instantOn, moveClock } from "./clock.js";

const DAY = Date.UTC(2026, 11, 8, 12);

it("a day stands for its noon", () => {
  expect(instantOn("2026-12-08")).toBe(DAY);
});

it.each(["2026-02-30", "8 December", "2026-12-8", ""])("`%s` is not a day", (day) => {
  expect(() => instantOn(day)).toThrow(`\`${day}\` is not a day`);
});

it("this process lives on that day until it is undone", () => {
  const before = Date.now();
  const undo = moveClock(DAY);
  const [moved, day] = [Date.now(), new Date().toISOString().slice(0, 10)];
  const written = new Date("2026-01-05").toISOString();
  undo();
  expect(moved - DAY).toBeLessThan(1_000);
  expect(day).toBe("2026-12-08");
  expect(written).toBe("2026-01-05T00:00:00.000Z");
  expect(Math.abs(Date.now() - before)).toBeLessThan(5_000);
});

it("a page gets the same clock before its own scripts", () => {
  const script = clockScript(DAY).replace(/^<script>|<\/script>$/g, "");
  expect(runInNewContext(`${script}; new Date().toISOString().slice(0, 10)`)).toBe("2026-12-08");
});
