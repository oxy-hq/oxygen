/** The tables of the made-up world: each is made the first time a question reads it. */

import type { Book } from "./book.js";
import { Books, ownBook } from "./books.js";
import { seedOf } from "./chance.js";
import { type Columns, newColumn } from "./columns.js";
import type { Copies } from "./copies.js";
import type { Database } from "./database.js";
import { linksOf, nameByKey } from "./links.js";
import { filled } from "./makers.js";
import type { Everywhere, Making } from "./making.js";
import { OPEN_FOR, recordDays } from "./records.js";
import { type Combination, rowKeys } from "./row-keys.js";
import { type Described, type RowShape, rowShape } from "./row-shape.js";
import { type Table, TableList } from "./table-list.js";

const STILL_OPEN =
  /(^|[^a-z])(open|outstanding|pending|unfulfilled|unpaid|in_transit|upcoming|backlog)([^a-z]|$)/;

export class Tables extends TableList {
  private readonly made = new Map<string, Promise<void>>();
  private readonly shapes = new Map<Table, RowShape>();
  private books: Books | undefined;

  constructor(
    private readonly database: Database,
    private readonly everywhere: Everywhere,
    private readonly copies: Copies
  ) {
    super();
  }

  /** The table as its twin describes it, where it has one. */
  private described(table: Table): Described {
    const { view, sql, named } = table.twin ?? table;
    return { ...table, view, sql, named };
  }

  shapeOf(table: Table): RowShape {
    const known = this.shapes.get(table);
    if (known) return known;
    const shape = rowShape(this.described(table), this.everywhere);
    this.shapes.set(table, shape);
    return shape;
  }

  /**
   * Which tables share a book is settled once, over all tables known by then,
   * so that no answer depends on what was asked before.
   */
  settled(): Books {
    if (this.books) return this.books;
    const all = this.all().map((table) => ({ table, shape: this.shapeOf(table) }));
    const described = all.map(({ table, shape }) => ({ table: this.described(table), shape }));
    this.books = new Books(described, this.everywhere);
    return this.books;
  }

  /**
   * The table's name in the database, with its rows in it. A question that needs `more` columns
   * gets a copy of its own that has them. The table itself stays as it is, so that no answer
   * depends on what was asked before. A copy of one of the app's own tables has what that one has.
   */
  async ready(table: Table, more: Columns = new Map()): Promise<string> {
    if (await this.copies.put(table)) return table.id;
    const said = [...more.values()]
      .map((one) => [one.name, one.kind, ...one.words].join(":"))
      .sort();
    const id = said.length ? `${table.id}_${seedOf(said.join("&"))}` : table.id;
    const making = this.made.get(id) ?? this.make(id, table, more);
    this.made.set(id, making);
    await making;
    return id;
  }

  /** The rows of a table, by the names of its columns. */
  async rowsIn(table: Table): Promise<Array<Record<string, unknown>>> {
    const sql = `SELECT * FROM made_up.${await this.ready(table)}`;
    const { columns, rows } = await this.database.read(sql, [], true);
    return rows.map((row) => Object.fromEntries(columns.map((name, at) => [name, row[at]])));
  }

  /** What each row is about. A list of open orders holds only the orders of the last weeks. */
  private rowsOf({ name, view }: Described, { about }: RowShape): Combination[] {
    const { things, calendar } = this.everywhere;
    const rows = this.settled().rowsOf(about);
    const days = STILL_OPEN.test(view?.name ?? name)
      ? recordDays(about, rows, things, calendar)
      : undefined;
    return days ? rows.filter((_, at) => calendar.today - (days[at] as number) <= OPEN_FOR) : rows;
  }

  private async make(id: string, table: Table, more: Columns): Promise<void> {
    const columns: Columns = new Map([...table.columns, ...more]);
    // Whoever only counts its rows names no column of a table.
    if (columns.size === 0) columns.set("id", newColumn("id"));
    const known = this.shapeOf(table);
    // What a row is does not change by the columns a question adds.
    const { everywhere } = this;
    const added = more.size ? linksOf({ ...table, columns }, everywhere) : [];
    const shape = { ...known, links: new Map([...added, ...known.links]) };
    const described = { ...this.described(table), columns };
    nameByKey(described, shape, everywhere);
    const books = this.settled();
    const rows = this.rowsOf(described, shape);
    let own: Book | undefined;
    const making: Making = {
      table: described,
      shape,
      keys: rowKeys(shape, rows, everywhere.things, everywhere.calendar),
      everywhere,
      book: (stem) => {
        const shared = books.of(shape.about, stem);
        if (shared) return shared;
        own ??= ownBook(described, shape.about, rows, everywhere);
        return own;
      }
    };
    await this.database.fill(
      id,
      [...columns.values()].map((column) => filled(column, making)),
      making.keys.count
    );
  }
}
