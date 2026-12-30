/** The tables of the made-up world, by the names the data model and SQL texts give them. */

import type { Column, ViewColumns } from "./columns.js";
import type { DataModel, View } from "./data-model.js";
import type { Described } from "./row-shape.js";
import type { Named } from "./things.js";
import type { ViewSql } from "./view-sql.js";

export interface Table extends Described {
  /** What the database calls it. */
  id: string;
  /** The table this one is a copy of. */
  twin?: Table;
}

/** What was read off a data model, by the view's name. */
export interface ModelFacts {
  columns: Map<string, ViewColumns>;
  named: Map<string, Named[]>;
  sqls: Map<string, ViewSql>;
}

/** Whether nearly every column of `table` is in `other` too. */
function sameColumns(table: Described, other: Described): boolean {
  const names = [...table.columns.keys()];
  return names.filter((name) => other.columns.has(name)).length >= names.length * 0.8;
}

const lastName = (name: string): string => name.split(".").at(-1)?.toLowerCase() ?? "";

export class TableList {
  private readonly byName = new Map<string, Table>();
  private readonly byView = new Map<string, Table>();

  /** Adds the tables the views of a data model read. */
  addModel(model: DataModel, { columns, named, sqls }: ModelFacts): void {
    for (const view of model.views.values()) {
      const name = view.table?.replaceAll('"', "") ?? `view ${view.name}`;
      const table = this.add({
        name,
        view,
        columns: columns.get(view.name)?.columns ?? new Map<string, Column>(),
        named: named.get(view.name) ?? [],
        sql: sqls.get(view.name)
      });
      this.byView.set(view.name, table);
    }
    for (const table of this.byName.values()) table.twin = this.twinOf(table);
  }

  /**
   * The view another one is a copy of: `sales_metrics` holds the rows of
   * `sales`, only stored, so a row of either is the same thing.
   */
  private twinOf(table: Table): Table | undefined {
    const name = table.view?.name ?? "";
    const longest = [...this.byView]
      .filter(([other]) => name.startsWith(`${other}_`))
      .sort(([a], [b]) => b.length - a.length);
    return longest.map(([, other]) => other).find((other) => sameColumns(table, other));
  }

  /** The table by this name, with the columns of `table` it did not have. Only before the first question. */
  add(table: Described): Table {
    const known = this.find(table.name);
    if (known) {
      for (const [name, column] of table.columns) {
        if (!known.columns.has(name)) known.columns.set(name, column);
      }
      return known;
    }
    const made = { ...table, id: `t${this.byName.size}` };
    this.byName.set(table.name.toLowerCase(), made);
    return made;
  }

  ofView(view: View): Table {
    return this.byView.get(view.name) as Table;
  }

  /** The table a SQL text calls `name`, also when only one of the two says which schema it is in. */
  find(name: string): Table | undefined {
    const exact = this.byName.get(name.toLowerCase());
    if (exact || name.startsWith("view ")) return exact;
    const near = this.all().filter(
      (table) =>
        lastName(table.name) === lastName(name) && !(table.name.includes(".") && name.includes("."))
    );
    return near.length === 1 ? near[0] : undefined;
  }

  all(): Table[] {
    return [...this.byName.values()];
  }
}
