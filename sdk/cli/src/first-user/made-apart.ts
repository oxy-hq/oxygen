/**
 * What the second look is told of the rows behind the pictures: the columns the
 * app reads, with what the real ones are worked out from, and the tables that
 * only the app writes.
 *
 * The made-up rows follow a formula of the data model, but not the SQL of its
 * views and not what the app does before it saves. So a profit that a view
 * works out is not what the costs beside it leave, and a file has another total
 * than its lines: only who knows the real ones can tell that from a fault.
 */

import { readFileSync } from "node:fs";
import type { LocalApp } from "../local-app/app.js";
import { filesUnder, loadDataModel, type Measure } from "../sample-data/data-model.js";
import { migrationsIn } from "../sample-data/own-tables.js";

/** The app's own source, its functions among it. */
const SOURCE = /(?<!\.(?:test|spec|d))\.[mc]?[jt]sx?$/;
const NOT_THE_APP = /^(?:node_modules|dist|out|build|coverage|public|tests?|e2e|__tests__|\..*)$/;

/** Characters for one column, and for a whole list: a model can hold thousands of them. */
const FOR_ONE = 300;
const FOR_ALL = 24_000;

/** A column or a number of the data model. */
type Member = Pick<Measure, "name" | "expr" | "description"> & { filters?: string[] };

/** `profit = sum(sales) - sum(costs): what is left of the sales` */
function lineOf({ name, expr = name, filters = [], description }: Member): string {
  const formula = [expr, ...filters].join(" where ");
  const made = formula === name ? name : `${name} = ${formula}`;
  return [made, description].filter(Boolean).join(": ").replace(/\s+/g, " ").slice(0, FOR_ONE);
}

/** The members of the data model that the app names anywhere in its source. */
function columnsOf({ dir, workspace }: LocalApp): string[] {
  const source = filesUnder(dir, SOURCE, NOT_THE_APP).map((file) => readFileSync(file, "utf8"));
  const names = new Set(source.join("\n").match(/\w+/g));
  return [...loadDataModel(workspace).views.values()]
    .filter(({ name }) => names.has(name))
    .flatMap(({ dimensions, measures }): Member[] => [...dimensions, ...measures])
    .filter(({ name }) => names.has(name))
    .map(lineOf);
}

const CREATED = /\bcreate\s+table\s+(?:if\s+not\s+exists\s+)?["\w.]*?(\w+)"?\s*\(([^;]*)\)/gi;
const COLUMN =
  /(?:^|,)\s*(?!(?:primary|constraint|unique|check|foreign|exclude)\b)"?(\w+)"?\s+\w/gi;

/** `uploads (status, total, …)` for each table that a migration of the app makes. */
const tablesOf = (app: LocalApp): string[] =>
  [...migrationsIn(app), ...migrationsIn(app, "airhouseMigrations")]
    .flatMap(({ sql }) => [...sql.replace(/--[^\n]*/g, "").matchAll(CREATED)])
    .map(([, table, columns = ""]) => {
      const names = [...columns.matchAll(COLUMN)].map(([, name]) => name);
      return `${table} (${names.join(", ")})`;
    });

const listed = (heading: string, lines: string[]): string[] =>
  lines.length === 0 ? [] : [[heading, ...new Set(lines)].join("\n- ").slice(0, FOR_ALL)];

/** How the rows of `app` would hang together if they were real. */
export const madeApart = (app: LocalApp): string =>
  [
    ...listed(
      "What the columns are in real life, in the words of the data model, which the user never saw. What stands behind a = was worked out here too; a column without one was made up by itself, whatever its words say. What the app works out from them is its own work and has to be right:",
      columnsOf(app)
    ),
    ...listed(
      "Tables that only the app writes. Its real rows fit each other: a total is the sum of its lines, an entry balances, what was replaced is gone, and it can read every one. Here they are made up too, column by column, and hardly any of this holds:",
      tablesOf(app)
    )
  ].join("\n\n");
