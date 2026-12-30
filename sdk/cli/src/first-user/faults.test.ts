/** Which failed calls of a function are told as a fact about the app. */

import { expect, it } from "vitest";
import type { Heard } from "../demo/troubles.js";
import { ownApp } from "../testing/own-app.js";
import { type Failed, faultOf } from "./faults.js";

const file = "functions/save-note.ts";
const app = ownApp({ functions: { "save-note": "" } });
const call = { kind: "function", name: "save-note" } as Heard["call"];

it.each<[string, Partial<Heard["run"]>, Failed | undefined]>([
  [
    "what the platform refused it",
    { refused: ["ctx.oltp: cannot bind a number"] },
    { what: "save-note answered 500: Not saved. ← ctx.oltp: cannot bind a number", file }
  ],
  [
    "what it threw, with the line",
    { thrown: `function threw: TypeError: x\n    at ${file}:12` },
    { what: `save-note failed: TypeError: x (${file}:12)`, file }
  ],
  ["not its own no, which may only wait for a row that nobody made up", {}, undefined],
  ["not a row that is not there", { refused: ["query failed: [23503] no such item"] }, undefined]
])("a function that ended with a 500: %s", (_, inside, fault) => {
  const run = { call, status: 500, logs: [], refused: [], outside: [], wouldHave: [], ...inside };
  const answer = { status: 500, json: { message: "Not saved." }, thrown: run.thrown };
  expect(faultOf(app, { call, answer, run })).toEqual(fault);
});
