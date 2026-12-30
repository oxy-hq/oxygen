/**
 * The entries of a book: every combination of the things its tables are about,
 * such as an item in a store. An entry about a record, such as an order, has
 * the one day the record was made; any other has every day.
 */

import { type Seed, seedOf, stir } from "./chance.js";
import type { Everywhere } from "./making.js";
import { recordDays, recordIn, type State, stateOf } from "./records.js";
import type { Combination } from "./row-keys.js";
import type { Link } from "./row-shape.js";
import { type Groups, groupsOf } from "./totals.js";

export class Entries {
  /** The day of each entry, when an entry is a record: an order was placed once. */
  readonly days: Int32Array | undefined;
  /** The number of days each entry has. */
  readonly span: number;

  constructor(
    readonly about: Link[],
    readonly entries: Combination[],
    readonly everywhere: Everywhere
  ) {
    const { calendar, things } = everywhere;
    this.days = recordDays(about, entries, things, calendar);
    this.span = this.days ? 1 : calendar.today - calendar.since + 1;
  }

  /** Each entry is a record with a day of its own, not a thing that sells every day. */
  get ofRecords(): boolean {
    return this.days !== undefined;
  }

  /** The record each entry is about, if it is about one. */
  get record(): Link | undefined {
    return this.about[recordIn(this.about, this.everywhere.things)];
  }

  /** Where in an entry the first thing of one of these kinds stands; -1 when there is none. */
  partOfKind(kinds: RegExp): number {
    const { things } = this.everywhere;
    return this.about.findIndex(({ thing }) => kinds.test(things.kind(thing)));
  }

  /** Where in an entry the thing with this role stands. */
  partOf(role: string): number {
    return this.about.findIndex((link) => link.role === role);
  }

  /** The entries by what they have of `about`, in the order of their first one. */
  groups(about: Link[]): Groups {
    return groupsOf(
      this.entries,
      about.map(({ role }) => this.partOf(role))
    );
  }

  /** How far the record of an entry has got. */
  stateOf(entry: number): State {
    const { record, days } = this;
    if (!record || !days) return "all";
    const number = this.entries[entry]?.[this.partOf(record.role)] as number;
    return stateOf(record.thing, number, this.everywhere.calendar.today - (days[entry] as number));
  }

  /** A seed for each entry, out of what it is about. */
  seeds(what: string): Seed[] {
    const order = this.about.map(({ role }, at) => ({ role, at }));
    order.sort((a, b) => (a.role < b.role ? -1 : 1));
    const base = seedOf(`${what}|${order.map(({ role }) => role).join("+")}`);
    return this.entries.map((entry) => {
      let seed = base;
      for (const { at } of order) seed = stir(seed, entry[at] as number);
      return seed;
    });
  }
}
