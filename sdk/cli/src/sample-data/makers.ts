/** How each column of a table gets its value: the name or the code of a thing, or by its kind. */

import { dayNumber, dayText, monthText } from "./calendar.js";
import { below } from "./chance.js";
import { codeOf } from "./codes.js";
import { type Column, newColumn } from "./columns.js";
import type { FilledColumn, Kept } from "./database.js";
import { dayMaker, dayMakerAs, instantMaker } from "./dates.js";
import { booleanMaker, isFlag } from "./flags.js";
import { jsonMaker } from "./json-texts.js";
import { codeSaid } from "./links.js";
import { type Maker, type Making, seeds, thingIn } from "./making.js";
import { nameOf, searchTerm } from "./names.js";
import { numberMaker } from "./numbers.js";
import { isWordFor } from "./owners.js";
import type { Link } from "./row-shape.js";
import { textMaker } from "./texts.js";
import { SEARCH_TERM } from "./things.js";
import { isCode, lookOf } from "./words.js";

const NAMES_IT = /(name|title|description|label)$/;
const BARE = /^((display|full|short|long)_)?(name|title|description|label)$/;
/** `form_def` holds forms. */
const OF_WHAT = /_(def|definition|template|setting|record|row|entry)$/;

/** What a column that names a thing holds: its name, its word from a list, or its code. */
function thingMaker(one: Column, link: Link, numbers: Int32Array, making: Making): Maker {
  const { things, looks } = making.everywhere;
  const { thing, words } = link;
  // `Item number of the kit`: it holds what the model keeps in `item_number`.
  const code = codeSaid(one, things);
  const column = code && things.named(code) === thing ? { ...one, name: code } : one;
  if (words) return (row) => words[((numbers[row] as number) - 1) % words.length];
  const called =
    (as: (number: number) => unknown): Maker =>
    (row) =>
      as(numbers[row] as number);
  if (thing === SEARCH_TERM) return called(searchTerm);
  const name = column.name.toLowerCase();
  const isWord = name === thing || (!lookOf(column) && isWordFor(name, thing, things));
  const isName = NAMES_IT.test(name) || (isWord && !isCode(column));
  if (column.kind !== "text" || !isName) {
    const look = looks.of(column.name, thing);
    return called((number) => codeOf(column, thing, things.turnOf(thing, number), look));
  }
  // `name` and `label` alone do not say what is named: the thing itself does.
  const what = BARE.test(name) ? thing.replace(/^own /, "").replace(OF_WHAT, "") : name;
  return called((number) => nameOf(things.kind(thing), number, what));
}

const listMaker = (column: Column, making: Making): Maker<number[]> => {
  const seed = seeds(making, column, column.name, { day: true });
  return (row) => [1, 2, 3].map((one) => one * (4 + below(9, seed(row))));
};

/** A key made of other columns holds their values, joined: a day as `2026-12-25`, not as a number. */
function joinedMaker(parts: string[], making: Making): Maker<string> {
  const makers = parts.flatMap((name): Maker[] => {
    const column = making.table.columns.get(name);
    if (!column) return [];
    const { make, kept } = plainMaker(column, making);
    return [kept === "date" ? (row) => dayText(make(row) as number) : make];
  });
  return (row) => makers.map((make) => String(make(row))).join("|");
}

interface Made {
  kept: Kept;
  make: Maker;
}

function numberOrFlag(column: Column, making: Making): Maker {
  if (!isFlag(column)) return numberMaker(column, making);
  const says = booleanMaker(column, making);
  return (row) => Number(says(row));
}

const BY_KIND: Record<
  Column["kind"],
  [kept: Kept, make: (column: Column, making: Making) => Maker]
> = {
  text: ["text", textMaker],
  number: ["number", numberOrFlag],
  boolean: ["boolean", booleanMaker],
  date: ["date", dayMaker],
  datetime: ["datetime", instantMaker],
  month: ["text", dayMakerAs(monthText)],
  dayNumber: ["number", dayMakerAs(dayNumber)],
  dayText: ["text", dayMakerAs((day) => String(dayNumber(day)))],
  list: ["numbers", listMaker]
};

/** Which load of the data a row came with: the page asks for the latest, and there is one. */
const LOAD = /^((build|run|batch|load|snapshot|generation|version|import)_id|_aw_load\w*|build)$/;

/** What one key of a JSON column holds: the code or the name of what the column points at, or a text. */
function insideJson(column: Column, making: Making): (key: string) => Maker {
  const link = making.shape.links.get(column.name);
  const numbers = thingIn(making, column);
  return (key) => {
    const name = key.split(".").at(-1) as string;
    const inside = newColumn(name === "value" || name === "id" ? `${column.name}_id` : name);
    if (!link || !numbers) return textMaker(inside, making);
    return thingMaker(inside, link, numbers, making);
  };
}

function plainMaker(column: Column, making: Making): Made {
  const { joined, kinds, links } = making.shape;
  const parts = joined.get(column.name);
  if (parts) return { kept: "text", make: joinedMaker(parts, making) };
  if (column.jsonKeys.size) {
    return { kept: "text", make: jsonMaker(column, insideJson(column, making)) };
  }
  if (kinds?.column === column.name) {
    return { kept: "text", make: (row) => kinds.words[making.keys.kind?.[row] ?? 0] };
  }
  const numbers = thingIn(making, column);
  const link = links.get(column.name);
  if (numbers && link && (column.kind === "text" || column.kind === "number")) {
    return { kept: column.kind, make: thingMaker(column, link, numbers, making) };
  }
  const [kept, make] = BY_KIND[column.kind];
  if (LOAD.test(column.name)) return { kept, make: () => (kept === "number" ? 1001 : "1001") };
  return { kept, make: make(column, making) };
}

/** The values of `column` for every row of the table. */
export function filled(column: Column, making: Making): FilledColumn {
  const { kept, make } = plainMaker(column, making);
  const values = Array.from({ length: making.keys.count }, (_, row) => make(row));
  const whole = kept === "number" && values.every((one) => one === null || Number.isInteger(one));
  return { name: column.name, kept: whole ? "whole" : kept, values };
}
