import { describe, expect, it } from "vitest";
import type { Answer } from "../local-app/answers.js";
import type { DataCall } from "../local-app/calls.js";
import type { FunctionRun } from "../sample-data/own-functions.js";
import { besides, faultIn, type Heard, troubleIn } from "./troubles.js";

const called = (over: Partial<DataCall> = {}): DataCall => ({
  kind: "function",
  name: "save-order",
  method: "POST",
  path: "/",
  query: "",
  body: {},
  ...over
});

/** A function that ran and answered so. */
function ran(answer: Answer, inside: Partial<FunctionRun> = {}): Heard {
  const call = called();
  const nothing = { logs: [], refused: [], outside: [], wouldHave: [] };
  return { call, answer, run: { call, status: answer.status, ...nothing, ...inside } };
}
const no = (message: string): Answer => ({ status: 500, json: { message } });

describe("why a box on the page is red", () => {
  it.each<[string, Heard, string]>([
    [
      "a function that threw, with the line of its source",
      ran({
        status: 500,
        thrown: "function threw: TypeError: x\n    at functions/save.ts:12\n    at b"
      }),
      "save-order failed: TypeError: x (functions/save.ts:12)"
    ],
    [
      "what the platform had said to a function that caught it",
      ran(no("Could not be saved."), { refused: ["ctx.tx: cannot bind a number\nSQL: …"] }),
      "save-order answered 500: Could not be saved. ← ctx.tx: cannot bind a number"
    ],
    [
      "a question to the data model",
      {
        call: called({
          kind: "semantic",
          body: { measures: ["a.total"], dimensions: ["b.x", "b.y", "b.z", "b.w"] }
        }),
        answer: { status: 400, json: { error: "Dimension 'b.w' not found" } }
      },
      "the data model, asked for a.total, b.x, b.y and 2 more, answered 400: Dimension 'b.w' not found"
    ],
    [
      "SQL of the page",
      {
        call: called({ kind: "sql", body: { sql: "SELECT a\n  FROM t" } }),
        answer: no("no table")
      },
      "the SQL `SELECT a FROM t` answered 500: no table"
    ],
    [
      "a function that had its answer, and failed in what it did not wait for",
      ran({ status: 200, json: {} }, { thrown: "function threw: HostError: ctx.oltp: no table" }),
      "save-order failed: HostError: ctx.oltp: no table"
    ],
    [
      "a call that says no more than no",
      { call: called({ kind: "semantic", body: null }), answer: { status: 500 } },
      "the data model, asked for nothing, answered 500: it did not say why"
    ]
  ])("%s", (_, heard, why) => {
    expect(troubleIn(heard)).toBe(why);
  });

  it("nothing when the page got its answer", () => {
    expect(troubleIn(ran({ status: 200, json: {} }))).toBeUndefined();
  });
});

describe("a function that says no in its own words", () => {
  const own = (inside: Partial<FunctionRun> = {}): Heard =>
    ran({ status: 409, json: { error: "That day is closed." } }, inside);

  it("does its work: that is told, and is no fault", () => {
    for (const refused of [[], ["ctx.oltp: exec: query failed: [23505] duplicate key value"]]) {
      expect(faultIn(own({ refused }))).toBeUndefined();
      // Who only asks why there was no answer still hears it.
      expect(troubleIn(own({ refused }))).toBe("save-order answered 409: That day is closed.");
      expect(besides(own({ refused }))).toEqual(["save-order answered 409: That day is closed."]);
    }
  });

  it("may say that it cannot be done now, which is no more of a fault", () => {
    const later = { status: 503, json: { error: "Moving. Try again in a few minutes." } };
    expect(faultIn(ran(later))).toBeUndefined();
    const refused = ["ctx.oltp: exec: no such table"];
    expect(faultIn(ran(later, { refused }))).toContain("no such table");
    expect(faultIn(ran({ ...later, thrown: "function threw: TypeError: x" }))).toContain(
      "TypeError"
    );
  });

  it("may hide a column that was forgotten, and may mean one that somebody left empty", () => {
    const refused = ["exec: [23502] null value in column author"];
    expect(faultIn(own({ refused }))).toBeUndefined();
    expect(besides(own({ refused }))).toEqual([
      `save-order answered 409: That day is closed. ← ${refused[0]} (It may be a no of its own.)`
    ]);
    expect(faultIn(ran(no("Not saved."), { refused }))).toContain("[23502]");
  });

  it("hides a fault when the platform had refused it something, or when nothing ran", () => {
    const bound = "ctx.tx: cannot bind a number";
    expect(faultIn(own({ refused: ["[23505]", bound] }))).toBe(
      `save-order answered 409: That day is closed. ← ${bound}`
    );
    expect(faultIn(ran(no("Not saved."), { refused: ["[23514] too many"] }))).toBe(
      "save-order answered 500: Not saved. ← [23514] too many"
    );
    const { run: _, ...nothingRan } = own();
    expect(faultIn(nothingRan)).toBe("save-order answered 409: That day is closed.");
  });
});

it("what only made-up rows stand in the way of is told so, and is no fault", () => {
  const there = ran(no("Not saved."), { refused: ["[23505] duplicate key"] });
  expect(faultIn(there)).toBeUndefined();
  expect(besides(there)).toEqual([
    "save-order answered 500: Not saved. ← [23505] duplicate key (It may be the made-up rows that are in the way.)"
  ]);
  const own = ran(no("Not saved."), { refused: ["[23505] duplicate key"], wasSavedBefore: true });
  expect(faultIn(own)).toBe("save-order answered 500: Not saved. ← [23505] duplicate key");
  expect(besides(own)).toEqual([]);
});

describe("what fails only because nothing leaves this machine", () => {
  it("is no trouble of the app's, unless the platform refused something as well", () => {
    const outside = ["maps.example"];
    const lost = ran(no("No answer."), { outside });
    expect(faultIn(lost)).toBeUndefined();
    expect(besides(lost)).toEqual(["save-order needs maps.example, which it did not get"]);
    const both = ran(no("No."), { outside, refused: ["ctx.oltp: no"] });
    expect(faultIn(both)).toBe("save-order answered 500: No. ← ctx.oltp: no");
  });

  it("is no excuse for a mistake that comes after it: that is told, and a person can tell", () => {
    const threw = (error: string) => ({ status: 500, thrown: `function threw: ${error}` });
    const said = "save-order failed: TypeError: author is undefined";
    const slip = ran(threw("TypeError: author is undefined"), { outside: ["rain.example"] });
    expect(faultIn(slip)).toBeUndefined();
    expect(besides(slip)[0]).toBe(`${said} (It may be so only without rain.example.)`);
    // What it says in its own words is that it went without.
    const own = ran(threw("Error: No weather."), { outside: ["rain.example"] });
    expect(besides(own)).toEqual(["save-order needs rain.example, which it did not get"]);
  });

  it("is told beside a good answer too: what went on without, and what would have been sent", () => {
    const inside = { wouldHave: ['emailed Sam: "Hi"'], refused: ["ctx.events: not declared"] };
    expect(besides(ran({ status: 200, json: {} }, inside))).toEqual([
      "save-order went on without ctx.events: not declared",
      'save-order would have emailed Sam: "Hi"'
    ]);
  });
});
