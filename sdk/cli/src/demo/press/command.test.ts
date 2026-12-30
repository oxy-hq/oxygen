/** `oxyc demo --press` as a command: what it prints and how it ends. What was found is made up here. */

import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { Command } from "commander";
import { beforeEach, expect, it, vi } from "vitest";
import { registerDemo } from "../../commands/demo-cli.js";
import { ownApp } from "../../testing/own-app.js";
import { ExitCode } from "../../util/errors.js";

const time = { presses: 5, screens: 2, seconds: 3, isKnown: true };
const works = { ...time, faults: [], doubts: [], gaps: [], notes: [] };
let found: object = works;
vi.mock("./index.js", () => ({ pressAll: async () => found }));
const sample = { gaps: () => [] };
vi.mock("../open.js", () => ({ openDemo: async (app: object) => ({ app, sample, close() {} }) }));
vi.mock("../shots.js", () => ({ takePictures: async () => ({ screens: [], distinct: 0 }) }));

let said = "";
beforeEach(() => {
  [said, found] = ["", works];
  process.env.OXYC_QUIET = "1";
  vi.spyOn(process.stdout, "write").mockImplementation((text) => {
    said += String(text);
    return true;
  });
});

const demo = (functions: Record<string, string>, ...more: string[]) => {
  const { dir, built } = ownApp({ functions });
  mkdirSync(built, { recursive: true });
  writeFileSync(join(built, "index.html"), "<main></main>");
  const program = new Command();
  registerDemo(program);
  return program.parseAsync(["demo", "--no-build", "--app-dir", dir, ...more], { from: "user" });
};

it("ends well when everything works, and gives a machine all of it", async () => {
  await demo({}, "--press");
  expect(said).toContain("pressed 5 things on 2 screens in 3 s, and found nothing");
  said = "";
  await demo({}, "--press", "--json");
  expect(JSON.parse(said)).toEqual(works);
});

it("ends as a check that failed when something does not work", async () => {
  found = { ...works, faults: [{ place: "/", way: ["Save"], what: "lost" }] };
  await expect(demo({}, "--press")).rejects.toMatchObject({ code: ExitCode.CHECK_FAILED });
  expect(said).toContain("✗ / › Save");
});

it("ends well when there is only something to look at", async () => {
  found = { ...works, doubts: [{ place: "/", way: ["Late only"], what: "it goes back" }] };
  await demo({}, "--press");
  expect(said).toContain("? / › Late only");
});

it("names what could not be made up, as something may fail for want of it", async () => {
  const told = vi.spyOn(process.stderr, "write").mockReturnValue(true);
  found = { ...works, gaps: ["migration 0002.sql: syntax error"] };
  await demo({}, "--press");
  expect(told).toHaveBeenCalledWith(expect.stringMatching(/not be made up: migration 0002/));
});

it("is no good news when nothing could be pressed", async () => {
  found = { ...works, presses: 0, isKnown: false };
  await expect(demo({}, "--press")).rejects.toMatchObject({ code: ExitCode.FAILURE });
  expect(said).toContain("pressed 0 things on 2 screens in 3 s, which says nothing of the app");
});

it("ends so, too, with pictures of an app that `oxyc publish` refuses", async () => {
  const save = "export default async (_req, ctx) => { await ctx.oltp.exec('DELETE FROM notes'); };";
  const ended = demo({ save }, "--shots", "pictures");
  await expect(ended).rejects.toMatchObject({ code: ExitCode.CHECK_FAILED });
});

it.each([[["--press"]], [["--shots", "pictures"]]])(
  "leaves at once and without a word when the person stops %s",
  async (how) => {
    const exit = vi.spyOn(process, "exit").mockReturnValue(undefined as never);
    const stop = async () => {
      exit.mockClear();
      process.emit("SIGINT");
      await new Promise(setImmediate);
      return exit.mock.calls;
    };
    // The tests before this one listen as well, each of them once.
    await stop();
    await demo({}, ...how);
    expect(await stop()).toEqual([[130]]);
  }
);
