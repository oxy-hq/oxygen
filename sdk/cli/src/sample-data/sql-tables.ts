/**
 * Tables that no data model describes, told from the SQL that reads them:
 * which columns they have, what those hold, and which of them name one thing
 * because a join holds them against each other.
 */

import { addUses, type UsesByColumn } from "./column-uses.js";
import { type Column, type Columns, newColumn } from "./columns.js";
import type { Described } from "./row-shape.js";
import { type Declared, settle } from "./sql-columns.js";
import { type SqlReads, usesIn } from "./sql-reads.js";
import type { TableColumnName } from "./sql-scopes.js";
import { namedByJoins, pointsTo, thingIn } from "./sql-things.js";
import type { Named, Things } from "./things.js";
import { Unions } from "./unions.js";

const nodeOf = ({ table, column }: TableColumnName): string => `${table}\n${column}`;

/** Reads any number of SQL texts, then says what tables they are about. */
export class SqlTables {
  private readonly tables = new Map<string, Columns>();
  private readonly same = new Unions();
  private readonly compared = new Map<string, TableColumnName>();

  constructor(
    private readonly things: Things,
    private readonly declared: Declared
  ) {}

  /** Takes in the columns of one table, and what a text shows of them. */
  addTable(name: string, columns: Iterable<string>, uses: UsesByColumn): void {
    const known = this.tables.get(name) ?? new Map<string, Column>();
    this.tables.set(name, known);
    for (const column of columns) {
      const one = known.get(column) ?? newColumn(column);
      const shown = uses.get(column);
      if (shown) addUses(one, shown);
      known.set(column, one);
    }
  }

  add(reads: SqlReads): void {
    for (const [name, columns] of reads.tables) {
      this.addTable(name, columns.keys(), usesIn(reads, name));
    }
    for (const [left, right] of reads.same) this.areSame(left, right);
  }

  private areSame(left: TableColumnName, right: TableColumnName): void {
    for (const one of [left, right]) this.compared.set(nodeOf(one), one);
    this.same.join(nodeOf(left), nodeOf(right));
  }

  /** `item_id` and `item_ref` hold the `id` of `items`, also where only the page joins them. */
  private joinByName(): void {
    const keys = [...this.tables].filter(([, columns]) => columns.has("id")).map(([one]) => one);
    for (const [table, columns] of this.tables) {
      for (const column of columns.keys()) {
        const to =
          /_(ref|id)$/.test(column) && keys.find((one) => thingIn(one) === pointsTo(column));
        if (to) this.areSame({ table, column }, { table: to, column: "id" });
      }
    }
  }

  /** The things each table names, by the table's name. */
  private named(): Map<string, Named[]> {
    this.joinByName();
    const groups = new Map<string, TableColumnName[]>();
    for (const [node, one] of this.compared) {
      const group = this.same.of(node);
      groups.set(group, [...(groups.get(group) ?? []), one]);
    }
    return namedByJoins(groups.values(), this.things);
  }

  /** Lets every table know what these name. Only before the first question. */
  teach(): void {
    for (const things of this.named().values()) this.things.learn(things);
    for (const columns of this.tables.values()) {
      for (const column of columns.keys()) this.things.speaks(column);
    }
  }

  /** `listed`: the words an app says a column takes, by its table and name, or by its name. */
  described(listed?: ReadonlyMap<string, string[]>): Described[] {
    const named = this.named();
    return [...this.tables].map(([name, columns]) => {
      for (const column of columns.values()) {
        const words = listed?.get(`${name}.${column.name}`) ?? listed?.get(column.name);
        if (words) Object.assign(column, { words: new Set(words), closed: true });
        settle(column, this.declared);
      }
      const things = named.get(name) ?? [];
      for (const { thing } of things) this.things.add(thing);
      return { name, columns, named: things };
    });
  }
}
