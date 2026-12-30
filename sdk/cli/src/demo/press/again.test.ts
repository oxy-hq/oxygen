import { expect, it } from "vitest";
import { type Way, waysTo } from "./again.js";
import type { Step } from "./hand.js";
import type { Control } from "./parts.js";

const step = (key: string, kind: Control["kind"] = "button", value?: string) =>
  ({ control: { key, kind }, value }) as Step;

const [name, tab, shelf] = [step("name", "field"), step("tab", "tab"), step("shelf", "field", "1")];
const [print, other, save] = [step("print"), step("shelf", "field", "2"), step("save")];
const done = [name, tab, shelf, print, other, save];

const waysOf = (steps: Step[], why?: string) =>
  waysTo({ steps } as Way, done, { why, what: "", key: "" }).map((way) => way.steps);

it("looks again by the way there, with all that was set, and for a fault all that was done", () => {
  expect(waysOf([save])).toEqual([
    [save],
    [name, tab, other, save],
    [name, tab, print, other, save]
  ]);
  expect(waysOf([save], "asks for a file")).toEqual([[save], [name, tab, other, save]]);
  expect(waysOf([save], "nothing comes of it that can be seen")).toEqual([[save]]);
});

it("takes for what was set only what came since the way began", () => {
  expect(waysOf([tab, save])[1]).toEqual([tab, other, save]);
});
