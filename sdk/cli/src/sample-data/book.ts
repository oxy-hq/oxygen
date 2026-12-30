/**
 * The book behind the amounts of some tables: what every combination of things
 * moved on every day.
 *
 * A table does not make up its own amounts. It adds up the entries that fall
 * together in one of its rows: a store's sales are what its items sold there,
 * a month is its days. So tables of different size agree.
 */

import { type From, followed, moved, stocked } from "./by-day.js";
import { Entries } from "./entries.js";
import { isSum, type Plan, planOf } from "./follows.js";
import type { Everywhere } from "./making.js";
import type { Combination } from "./row-keys.js";
import type { Link } from "./row-shape.js";
import { cents } from "./sizes.js";
import type { Sum } from "./sums.js";
import { addDays, addRecords, type Groups, type Total } from "./totals.js";
import { type Kept, sharesOf, sized } from "./usual.js";

/** The amounts of a book, by name. */
export interface Holds {
  kept: ReadonlyMap<string, Kept>;
  /** The amounts of each table that reads the book. */
  tables: Array<ReadonlySet<string>>;
}

export class Book extends Entries {
  private readonly cells = new Map<string, Float64Array>();
  /** Which of its amounts are made from others. */
  private readonly plan: Plan;

  constructor(
    about: Link[],
    entries: Combination[],
    everywhere: Everywhere,
    private readonly holds: Holds
  ) {
    super(about, entries, everywhere);
    const { kept, tables } = holds;
    this.plan = planOf(kept.keys(), {
      ofRecords: this.ofRecords,
      alike: (one, other) => kept.get(one)?.level === kept.get(other)?.level,
      tables
    });
  }

  /** Whether it holds amounts called `name`. */
  has(name: string): boolean {
    return this.holds.kept.has(name);
  }

  /** Several amounts added up, or taken off, cell by cell. */
  private added({ plus, minus }: Sum): Float64Array {
    const [first, ...more] = plus.map((name) => this.amounts(name));
    const less = minus.map((name) => this.amounts(name));
    const at = (all: Float64Array[], cell: number): number =>
      all.reduce((sum, one) => sum + (one[cell] as number), 0);
    return (first as Float64Array).map((own, cell) => cents(own + at(more, cell) - at(less, cell)));
  }

  private madeUp(name: string): Float64Array {
    const kept = this.holds.kept.get(name) as Kept;
    const made = this.plan.get(name);
    if (made && isSum(made)) return this.added(made);
    const from = (cells: Float64Array): From => ({ name, unit: kept.unit, cells });
    if (made) {
      const { times } = made;
      const isExact = times === "come" || times === "to come";
      return followed(this, from(this.amounts(made.from)), sharesOf(this, name, times), isExact);
    }
    return (kept.level ? stocked : moved)(this, from(sized(this, name, kept)));
  }

  /** The amounts called `name`: for each entry, one for each day. */
  private amounts(name: string): Float64Array {
    const known = this.cells.get(name);
    if (known) return known;
    const cells = this.madeUp(name);
    this.cells.set(name, cells);
    return cells;
  }

  /** Adds up the amounts called `name` by group. */
  total(name: string, groups: Groups): Total {
    const cells = this.amounts(name);
    if (this.days) return addRecords(cells, groups, this.days);
    return addDays(cells, groups, { since: this.everywhere.calendar.since, span: this.span });
  }

  /** What each group has of `name` on a usual day, or in a usual one of its records. */
  usually(name: string, groups: Groups): number[] {
    const { since, today } = this.everywhere.calendar;
    const total = this.total(name, groups);
    const records = new Map<number, number>();
    for (const group of groups.of) records.set(group, (records.get(group) ?? 0) + 1);
    return groups.keys.map(
      (_, group) => total(group, since, today) / (this.days ? (records.get(group) ?? 1) : this.span)
    );
  }
}
