import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { liveLines } from "./live.js";

const { isTTY, columns } = process.stderr;
let written = "";

beforeEach(() => {
  written = "";
  vi.stubEnv("OXYC_QUIET", "");
  vi.spyOn(process.stderr, "write").mockImplementation((text) => {
    written += String(text);
    return true;
  });
});
afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllEnvs();
  Object.assign(process.stderr, { isTTY, columns });
});

/** What a person sees after all of `text` was written to a terminal. */
function screenAfter(text: string): string[] {
  const lines = [""];
  let row = 0;
  // biome-ignore lint/suspicious/noControlCharactersInRegex: a terminal is moved with them
  for (const [whole, count, letter] of text.matchAll(/\u001b\[(\d*)([A-Za-z])|[\s\S]/g)) {
    if (letter === "A") row -= Number(count);
    else if (letter === "B") row += Number(count);
    else if (letter === "K") lines[row] = "";
    else if (whole === "\n") row += 1;
    else if (!letter && whole !== "\r") lines[row] += whole;
    lines[row] ??= "";
  }
  return lines;
}

it("the lines of the runs are written over, each in its own place and never on two lines", () => {
  Object.assign(process.stderr, { isTTY: true, columns: 28 });
  const live = liveLines(2);
  live.at(0, "run 1  1  Opens the app");
  live.at(1, "run 2  1  Opens the app");
  live.at(0, "run 1  2  Reads the whole list");
  live.over(1, "run 2  2 steps, job done");
  expect(screenAfter(written)).toEqual([
    "  run 1  2  Reads the whol…",
    "  run 2  2 steps, job done",
    ""
  ]);
});

it("each run is one line, at its end, when nobody watches", () => {
  Object.assign(process.stderr, { isTTY: false });
  const live = liveLines(2);
  live.at(0, "run 1  1  Opens the app");
  live.over(0, "run 1  2 steps, job done");
  expect(written).toBe("  run 1  2 steps, job done\n");
});
