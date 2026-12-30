/**
 * Which thing belongs to which: an order to one supplier, an item to one
 * category. It follows from their numbers alone, so every table that names
 * both says the same.
 */

import { below, type Seed, seedOf, sizeOf, stir } from "./chance.js";
import { recordBeside } from "./records.js";

/** How the parts of a tie between two things are written as one key. */
const tie = (parent: string, child: string): string => `${parent}\n${child}`;

/** Every one of `count` parents has a child before any has two; then the large ones have more. */
function byWeight(count: number, seed: Seed): (child: number) => number {
  const weights = Array.from({ length: count }, (_, at) => sizeOf(stir(seed, at)));
  const slots = weights.flatMap((weight, at) => Array(Math.ceil(weight * 4)).fill(at + 1));
  return (one) => (one <= count ? one : (slots[below(slots.length, stir(seed, -one))] as number));
}

export abstract class Belonging {
  /** Child → parent, when a row about the child names one parent. */
  private readonly ties = new Set<string>();
  private readonly parents = new Map<string, Int32Array>();
  private readonly children = new Map<string, number[][]>();

  /** How many things of this name there are. */
  abstract count(name: string): number;
  abstract kind(name: string): string;

  /** Every row about `child` names one `parent`: an order has one supplier. */
  follows(child: string, parent: string): void {
    if (child !== parent) this.ties.add(tie(parent, child));
  }

  /**
   * For each `child`, from 1, the `parent` it belongs to; `undefined` when
   * neither decides the other.
   */
  parentsOf(child: string, parent: string): Int32Array | undefined {
    const key = tie(parent, child);
    if (!this.ties.has(key)) return undefined;
    const known = this.parents.get(key) ?? this.sharedOut(child, parent);
    this.parents.set(key, known);
    return known;
  }

  private sharedOut(child: string, parent: string): Int32Array {
    const [children, count] = [this.count(child), this.count(parent)];
    const areRecords = [child, parent].every((one) => this.kind(one) === "record");
    const parentOf = areRecords
      ? (one: number) => recordBeside(parent, [child, one], this)
      : byWeight(count, seedOf(`belongs to|${tie(parent, child)}`));
    return Int32Array.from({ length: children + 1 }, (_, one) => (one ? parentOf(one) : 0));
  }

  /** The things a `child` has one of each. */
  parentNames(child: string): string[] {
    return [...this.ties]
      .map((key) => key.split("\n") as [string, string])
      .filter(([, one]) => one === child)
      .map(([parent]) => parent);
  }

  /** Every `child` that belongs to number `one` of `parent`. */
  childrenOf(parent: string, child: string, one: number): readonly number[] {
    const key = tie(parent, child);
    let lists = this.children.get(key);
    if (!lists) {
      lists = Array.from({ length: this.count(parent) + 1 }, () => []);
      this.parentsOf(child, parent)?.forEach((belongs, at) => {
        if (at > 0) lists?.[belongs]?.push(at);
      });
      this.children.set(key, lists);
    }
    return lists[one] ?? [];
  }
}
