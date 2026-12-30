/** The books behind the amounts of all tables, each made the first time a table reads it. */

import { amountOf } from "./amounts.js";
import { Book } from "./book.js";
import type { Everywhere } from "./making.js";
import { type Combination, combinations } from "./row-keys.js";
import type { Described, Link } from "./row-shape.js";
import { Sharing } from "./sharing.js";
import { isOfRecords, keyOf, type Shaped } from "./table-sizes.js";
import type { Kept } from "./usual.js";

/** The most entries of a book that has every day in it. */
const MOST_BY_DAY = 190;
/** The most entries of any other, and the most rows of a table without days. */
const MOST = 6000;

export class Books {
  private readonly made = new Map<string, Book>();
  private readonly sharing: Sharing;

  constructor(
    all: Iterable<Shaped>,
    private readonly everywhere: Everywhere
  ) {
    this.sharing = new Sharing(all, everywhere.things);
  }

  private bookCalled(home: string): Book {
    const known = this.made.get(home);
    if (known) return known;
    const { sharing } = this;
    const { things } = this.everywhere;
    const about = sharing.aboutOf(home);
    const readHere = sharing.sizes.flatMap(({ key, about: top, tables: its }) =>
      its.map((table) => ({
        top,
        table,
        stems: [...table.stems].filter(([stem]) => sharing.homeOf(key, stem) === home)
      }))
    );
    const tables = readHere.filter(({ stems }) => stems.length).map(({ table }) => table);
    const kept = new Map<string, Kept>();
    for (const { top, stems } of readHere) {
      for (const [stem, { unit, level }] of stems) {
        // The smallest table that tells of an amount says how much of it is believable.
        if (!kept.has(stem)) kept.set(stem, { unit, level, top });
      }
    }
    const isByDay =
      about.length > 1 && !isOfRecords(about, things) && tables.some((one) => one.dated);
    const entries = combinations(about, isByDay ? MOST_BY_DAY : MOST, things);
    const book = new Book(about, entries, this.everywhere, {
      kept,
      tables: tables.map(({ stems }) => new Set(stems.keys()))
    });
    this.made.set(home, book);
    return book;
  }

  /** The combinations of things that `about` has rows for. */
  rowsOf(about: Link[]): Combination[] {
    const key = keyOf(about);
    // A table that nobody knew of beforehand has no part in any book.
    if (about.length < 2 || !this.sharing.sizes.some((size) => size.key === key)) {
      return combinations(about, MOST, this.everywhere.things);
    }
    return this.bookCalled(this.sharing.homeOf(key)).groups(about).keys;
  }

  /** The book that tables about `about` read the amount `stem` in; `undefined` when none of them tells of it. */
  of(about: Link[], stem: string): Book | undefined {
    const book = this.bookCalled(this.sharing.homeOf(keyOf(about), stem));
    return book.has(stem) ? book : undefined;
  }
}

/** The book of a table that shares its amounts with no other. */
export function ownBook(
  table: Described,
  about: Link[],
  rows: Combination[],
  everywhere: Everywhere
): Book {
  const kept = new Map<string, Kept>();
  for (const column of table.columns.values()) {
    const amount = amountOf(column, table);
    if (amount) kept.set(amount.stem, { unit: amount.unit, level: amount.level, top: about });
  }
  const tables = [new Set(kept.keys())];
  return new Book(about, rows, everywhere, { kept, tables });
}
