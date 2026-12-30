import { expect, it } from "vitest";
import type { CallKind, DataCall } from "../../local-app/calls.js";
import type { FunctionRun } from "../../sample-data/own-functions.js";
import type { Heard } from "../troubles.js";
import type { Came } from "./hand.js";
import { judge } from "./judge.js";
import type { Control } from "./parts.js";

const callOf = (kind: CallKind, name: string) => ({ kind, name, path: `/${name}` }) as DataCall;

/** A function that ran, and how it ended. */
function ran(name: string, status: number, error = "", run: Partial<FunctionRun> = {}): Heard {
  const call = callOf("function", name);
  const none = { logs: [], refused: [], outside: [], wouldHave: [] };
  const answer = { status, json: { error }, thrown: run.thrown };
  return { call, answer, run: { call, status, ...none, ...run } };
}

/** A call that the platform refused by itself. */
const refused = (kind: CallKind, error: string): Heard => ({
  call: callOf(kind, "q"),
  answer: { status: 400, json: { error } }
});

const box = { kind: "box", name: "Milk", says: "Milk", state: "true", off: false } as Control;
const quiet = { step: { control: box }, now: undefined, there: [], isSaid: true, isSeen: true };
const none = { heard: [], broke: [], wrote: [], needs: [], looks: [], said: [], waits: [] };
const notesOn = (more: Partial<Came>) => judge({ ...quiet, ...none, ...more });

/** What came of it in words: a fault as it is, what may be meant with a `?`, and anything else with the reason before it. */
const judged = (more: Partial<Came>): string[] =>
  notesOn(more).map(
    ({ why, what, isDoubt }) => (why === undefined ? "" : `(${why}) `) + what + (isDoubt ? "?" : "")
  );

const thrown = "function threw: no such column\n    at functions/save.ts:7";
const full = { refused: ['query failed: [23514] violates check constraint "full_boxes"'] };
const there = { refused: ['query failed: [23505] duplicate key violates "days_pkey"'] };
const bank = { outside: ["bank.example"] };
const sent = { wouldHave: ["sent 12-27T08:54:53.5Z on"] };

it.each<[name: string, heard: Heard, said: RegExp]>([
  ["a function throws", ran("save", 500, "", { thrown }), /^save failed: .*column \(funct/],
  ["the SQL is wrong", refused("sql", "Parser Error: near “form”"), /^[^(].*Parser Error/],
  ["a join is left out", refused("sql", 'Binder Error: Table "l" not found!'), /^[^(].*Binder/]
])("a press is a fault when %s", (_name, heard, said) => {
  expect(judged({ heard: [heard] })).toEqual([expect.stringMatching(said)]);
});

it.each<[why: string, heard: Heard, said: string]>([
  ["its own function says no", ran("save", 400, "Five at a time.", full), "save answered 400: F"],
  ["needs what no demo has", ran("pay", 502, "No.", bank), "pay answered 502: No. ← bank.example"],
  ["as nothing leaves this machine", ran("a", 200, "", sent), "a: it would have sent 12-27 on"]
])("a press is no fault, and told, when it is so: %s", (why, heard, said) => {
  expect(judged({ heard: [heard] })).toEqual([expect.stringContaining(`${why}) ${said}`)]);
});

it.each([
  [ran("open", 500, "", there), "open answered 500: "],
  [refused("sql", "No matching columns found"), "the SQL"],
  [ran("read", 500, "No contract 'Kind B'"), "read answered 500: N"]
])("a press is one to look at when it may be the made-up rows: %#", (heard, said) => {
  const [what, ...others] = judged({ heard: [heard] });
  expect(what).toMatch(/\(It may be the made-up rows that are in the way\.\)\?$/);
  expect([what?.startsWith(said), others]).toEqual([true, []]);
});

const unbound = ran("a", 200, "", { refused: ["ctx.oltp: exec: cannot bind a number"] });
const forgot = { refused: ["ctx.oltp: exec: [23502] null value in column author"] };
const slip = ran("a", 500, "", { ...bank, thrown: "function threw: TypeError: no rate" });
const waits = ["still waiting for a: no answer after 20 s"];
it.each<[how: string, came: Partial<Came>, said: RegExp[]]>([
  ["went on without something", { heard: [unbound] }, [/^a went on without .*number\?$/]],
  ["forgot a column", { heard: [ran("a", 400, "No.", forgot)] }, [/^a answered 400: No. ← .*\?$/]],
  ["does not say so", { heard: [ran("a", 200, "", forgot)] }, [/^a went on without .*author\?$/]],
  ["slips after it went without a host", { heard: [slip] }, [/^a failed: TypeError.*\?$/]],
  ["never answers", { waits }, [/^still waiting for a: no answer after 20 s\?$/]],
  ["had only a made-up row in its way", { heard: [ran("a", 200, "", there)] }, []]
])("a press is one to look at, or none, when a function %s", (_how, came, said) => {
  expect(judged(came)).toEqual(said.map((what) => expect.stringMatching(what)));
});

it("a press is a fault when the page breaks, but not once more after a call that failed", () => {
  const broke = ["the page breaks: x is not a function"];
  expect(judged({ broke })).toEqual(broke);
  expect(judged({ broke, heard: [ran("save", 500, "Lost.")] })).toHaveLength(1);
  expect(judged({ broke, heard: [unbound] })).toHaveLength(2);
});

it("an error that the page wrote down is told beside a font it did not get, and not beside a script", () => {
  const wrote = ["the page writes down an error: no such state"];
  const [font, script] = ["fonts.example", "maps.example"].map((host) => [host]);
  expect(judged({ wrote, looks: font })).toEqual([
    `${wrote[0]}?`,
    "(needs what no demo has) fonts.example"
  ]);
  expect(judged({ wrote, needs: script })).toEqual(["(needs what no demo has) maps.example"]);
});

it("a no of a function is none when the page says so or did before, and else one to look at", () => {
  const heard = [ran("close-day", 409, "Count the drawer first.")];
  const said = "close-day answered 409: Count the drawer first.";
  expect(judged({ heard })).toEqual([`(its own function says no) ${said}`]);
  expect(judged({ heard, isSaid: false })).toEqual([`${said} The page does not say so.?`]);
  expect(notesOn({ heard, isSaid: false })[0]?.key).toBe(notesOn({ heard })[0]?.key);
});

it("a press that nobody can tell from none is told, and is one to look at when it takes away", () => {
  const pressing = (name: string, more: Partial<Came> = {}) =>
    judged({ isSeen: false, step: { control: { ...box, kind: "button", name } }, ...more });
  expect(pressing("Refresh")).toEqual(["(nothing comes of it that can be seen) "]);
  expect(pressing("Remove milk")).toEqual(["nothing comes of it that can be seen?"]);
  expect(pressing("Refresh", { isSeen: true })).toEqual([]);
  expect(pressing("Refresh", { now: { ...box, off: true } })).toEqual([]);
});

it("what came is the same thing whatever was typed, and whatever was made up", () => {
  const keyOf = (error: string) => notesOn({ heard: [ran("save", 500, error)] })[0]?.key;
  expect(keyOf("No shelf for “Milk 2”, 12 left.")).toBe(keyOf("No shelf for “Sample”, 9 left."));
  expect(keyOf("No shelf for “Milk 2”.")).not.toBe(keyOf("No room for “Milk 2”."));
});

const good = ran("set-count", 200);
const back = { heard: [good], now: box, isSaid: false };
const BACK = "it goes back to what it was, and nothing says why?";

it("a box that stands as it did is one to look at, whether the app asked anything or not", () => {
  expect([judged(back), judged({ ...back, heard: [] })]).toEqual([[BACK], [BACK]]);
});

const asks = { call: callOf("semantic", "q"), answer: { status: 200 } };
it.each<[why: string, more: Partial<Came>]>([
  ["it was changed", { now: { ...box, state: "false" } }],
  ["it lies under a dialog, where nobody can press it", { now: { ...box, turn: 90 } }],
  ["the page says something", { isSaid: true }],
  ["what it wrote is not kept here", { heard: [ran("a", 200, "", sent)] }],
  ["the page then asks the data model, which is made up", { heard: [good, asks] }]
])("a box that stands as it did is none when %s", (_why, more) => {
  expect(judged({ ...back, ...more })).not.toContain(BACK);
});

it("a field that stands as it did is one when something else was put into it", () => {
  const field: Control = { ...box, kind: "field", state: "12" };
  const typed = (value: string) => judged({ ...back, now: field, step: { control: field, value } });
  expect([typed("11"), typed("12")]).toEqual([[BACK], []]);
});
