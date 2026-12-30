import { describe, expect, it } from "vitest";
import { asJson, bindValue, type Json, readerFor } from "./bind.js";

const HALF_PAST = "2026-12-25T10:30:00";
const UUID = "018f8c1e-0000-7000-8000-000000000000";

it("a function's arguments are JSON by the time they are sent", () => {
  const at = new Date(Date.UTC(2026, 11, 25, 10, 30));
  expect(asJson([at, undefined, Number.NaN, 1.0])).toEqual([`${HALF_PAST}.000Z`, null, null, 1]);
});

describe("what the platform sends for `$1`", () => {
  it.each<[type: string, value: Json, sent: string | null]>([
    ["bool", true, "true"],
    ["int4", -42, "-42"],
    ["int4", null, null],
    ["float8", 12.75, "12.75"],
    ["text", "12.50", "12.50"],
    ["jsonb", { a: [1, null] }, '{"a":[1,null]}'],
    // Text that holds JSON goes in as one string, not as what it says.
    ["jsonb", '{"a":1}', '"{\\"a\\":1}"'],
    ["uuid", UUID, UUID],
    ["timestamptz", `${HALF_PAST}.125-08:00`, `${HALF_PAST}.125-08:00`],
    ["timestamp", `${HALF_PAST}.500Z`, `${HALF_PAST}.500Z`],
    ["date", "2026-12-25", "2026-12-25"],
    ["time", "10:30:00", "10:30:00"]
  ])("a %s takes %j", (type, value, sent) => {
    expect(bindValue(value, type, 1)).toBe(sent);
  });

  it.each<[type: string, value: Json, says: string]>([
    [
      "numeric",
      12.5,
      "cannot bind a number to parameter $2, which Postgres inferred as `numeric`. Bind it as " +
        "text and let Postgres cast — write `$2::text::numeric` in the SQL and pass a string."
    ],
    ["numeric", "12.50", "cannot bind a string to parameter $2, which Postgres inferred as"],
    ["numeric", null, "cannot bind null to parameter $2, which Postgres inferred as `numeric`"],
    ["_text", ["a"], "cannot bind an array to parameter $2, which Postgres inferred as `_text`"],
    ["text", 7, "cannot bind a number to parameter $2, which Postgres inferred as `text`"],
    ["int4", 1.5, "parameter $2 maps to Postgres `an integer`, which needs a whole JSON number"],
    ["uuid", "", "parameter $2 maps to Postgres `uuid`, which needs a UUID string"],
    ["timestamptz", HALF_PAST, "maps to Postgres `timestamptz`, which needs an RFC-3339 timestamp"],
    ["timestamp", `${HALF_PAST}+01:00`, "needs an ISO-8601 timestamp without an offset"],
    ["date", `${HALF_PAST}.000Z`, "maps to Postgres `date`, which needs a YYYY-MM-DD date"],
    ["time", "10:30", "maps to Postgres `time`, which needs an HH:MM:SS time"]
  ])("a %s refuses %j", (type, value, says) => {
    expect(() => bindValue(value, type, 2)).toThrow(says);
  });
});

it.each<[type: string, printed: string, value: unknown]>([
  ["bool", "f", false],
  ["int8", "4294967296", 4294967296],
  ["float8", "NaN", null],
  ["text", "tray", "tray"],
  ["jsonb", '{"a": 1}', { a: 1 }],
  ["timestamptz", "2026-12-25 10:30:00.5+00", `${HALF_PAST}.500000Z`],
  ["timestamp", "2026-12-25 10:30:00", `${HALF_PAST}.000000`],
  ["date", "2026-12-25", "2026-12-25"]
])("a function gets a %s that Postgres prints as %s", (type, printed, value) => {
  expect(readerFor("x", type)(printed)).toEqual(value);
});
