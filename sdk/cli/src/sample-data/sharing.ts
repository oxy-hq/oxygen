/**
 * Which tables share a book, so that their amounts agree.
 *
 * Tables about the same things always do. Tables of different size do when
 * they are about one thing in common and it is plain that they tell of the
 * same amount: the net sales of a store's day and those of an item in a store.
 * A single word such as `sales` is not enough: what an ad sold is not what
 * the company sold. Two such words are, or one that says more.
 *
 * An ad, a target or a keyword is in one campaign. A table that names it shares
 * the book of the campaigns, so what those had is what their ads did.
 */

import { isSum, planOf } from "./follows.js";
import { inOrder, type Link } from "./row-shape.js";
import { alikeIn, amountsOf, isOfRecords, keyOf, type Shaped, type Sized } from "./table-sizes.js";
import type { Things } from "./things.js";
import { Unions } from "./unions.js";

/** Whether two sizes have a thing in common, and none that is another one in each. */
function meet(a: Sized, b: Sized): boolean {
  const roles = new Map(a.about.map(({ role, thing }) => [role, thing]));
  const both = b.about.filter(({ role }) => roles.has(role));
  if (both.some(({ role, thing }) => roles.get(role) !== thing)) return false;
  return both.length > 0 || !a.about.length || !b.about.length;
}

/** One amount of the tables of one size. */
const amountKey = (size: string, stem: string): string => `${size}\n${stem}`;

export class Sharing {
  /** The tables by what they are about, the smallest first. */
  readonly sizes: Sized[];
  private readonly together = new Unions();
  /** An amount of small tables → the larger ones it is the sum of. */
  private readonly sums = new Map<string, string>();

  constructor(
    all: Iterable<Shaped>,
    private readonly things: Things
  ) {
    const bySize = new Map<string, Sized>();
    for (const one of all) {
      const { about } = one.shape;
      const key = keyOf(about);
      const known = bySize.get(key) ?? { key, about, tables: [] };
      known.tables.push(amountsOf(one));
      bySize.set(key, known);
    }
    this.sizes = [...bySize.values()].sort(
      (a, b) => a.about.length - b.about.length || (a.key < b.key ? -1 : 1)
    );
    const several = this.sizes.filter(({ about }) => about.length > 1);
    for (const one of several) {
      for (const other of several) {
        const isSame = one.key < other.key && this.shared(one, other).size > 0;
        if (isSame) this.together.join(one.key, other.key);
      }
    }
    for (const small of this.sizes) if (small.about.length < 2) this.place(small);
  }

  /** The amounts that are plainly the same in tables of the two sizes, which have a thing in common. */
  private shared(a: Sized, b: Sized): Set<string> {
    return meet(a, b) ? alikeIn(a, b, this.things) : new Set();
  }

  /** An amount of a small table is the sum of what the larger ones have that tell of most of it. */
  private place(small: Sized): void {
    const larger = this.sizes
      .filter(({ about }) => about.length > small.about.length)
      .map((one) => ({ key: one.key, stems: this.shared(small, one) }))
      .sort((a, b) => b.stems.size - a.stems.size);
    for (const { key, stems } of larger) {
      for (const stem of stems) {
        const own = amountKey(small.key, stem);
        if (!this.sums.has(own)) this.sums.set(own, key);
      }
    }
    if (larger[0]?.stems.size) this.goAlong(small);
    else this.joinCampaigns(small);
  }

  /** What is made from such an amount goes where that one is: the purchases with the clicks. */
  private goAlong({ key, about, tables }: Sized): void {
    const stems = new Map(tables.flatMap((table) => [...table.stems]));
    const plan = planOf(stems.keys(), {
      ofRecords: isOfRecords(about, this.things),
      alike: (one, other) => stems.get(one)?.level === stems.get(other)?.level,
      tables: []
    });
    const homeBy = (stem: string): string | undefined => {
      const made = plan.get(stem);
      const from = made && !isSum(made) ? homeBy(made.from) : undefined;
      return this.sums.get(amountKey(key, stem)) ?? from;
    };
    for (const stem of stems.keys()) {
      const home = homeBy(stem);
      if (home) this.sums.set(amountKey(key, stem), home);
    }
  }

  /** Ads whose table names the campaign of each are in the book of those campaigns. */
  private joinCampaigns(small: Sized): void {
    const { things } = this;
    const [ad] = small.about;
    const isAd = ({ thing }: Link): boolean => things.kind(thing) === "campaign";
    if (!ad || !isAd(ad)) return;
    // A campaign has several ads, so there are fewer of them.
    const holds = (link: Link): boolean =>
      isAd(link) && things.count(link.thing) < things.count(ad.thing);
    for (const campaign of small.tables.flatMap(({ beside }) => beside.filter(holds))) {
      for (const other of this.sizes) {
        if (!other.about.some(({ role }) => role === campaign.role)) continue;
        if (!alikeIn(small, other, things).size) continue;
        this.together.join(small.key, other.key);
        // From now on it is in that campaign in every table that names both.
        things.follows(ad.thing, campaign.thing);
      }
    }
  }

  // ---- what is asked of it

  /** The name of the book that tables of this size read, or read the amount `stem` in. */
  homeOf(key: string, stem = ""): string {
    const larger = this.sums.get(amountKey(key, stem));
    return larger === undefined ? this.together.of(key) : this.homeOf(larger, stem);
  }

  /** The things a book is about: all those of the tables in it. */
  aboutOf(home: string): Link[] {
    const links = this.sizes
      .filter(({ key }) => this.together.of(key) === home)
      .flatMap(({ about }) => about);
    const byRole = new Map(links.map((link) => [link.role, link]));
    return inOrder(byRole.values(), this.things);
  }
}
