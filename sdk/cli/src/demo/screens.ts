/**
 * Which screens of an app there are to open: the root, the ones its manifest
 * names, and every one that an opened screen links to.
 */

import type { LocalApp } from "../local-app/app.js";

/** An app has a dozen screens. More are a list that does not look like one. */
const MOST = 24;
/** A list links to one screen for each item: two of those that differ only in a number are opened. */
const OF_A_KIND = 2;

/** No screen: a server function, the runtime's own addresses, a file. */
const NO_SCREEN = /^(?:fn|__oxy)(?:\/|$)|\.(?!html?$)[a-z0-9]{1,8}$/i;

/** What `href` names inside the app, from its root; `undefined` when it leads elsewhere. */
export function screenAt(href: string, root: string): string | undefined {
  if (`${href}/` === root) return "";
  if (!href.startsWith(root)) return undefined;
  const { pathname, search, hash } = new URL(href);
  // Such an app shows what follows the `#`, whatever is before it.
  if (/^#!?\/./.test(hash)) return hash;
  const path = pathname.slice(new URL(root).pathname.length).replace(/\/+$/, "");
  return NO_SCREEN.test(path) ? undefined : path + search;
}

/** The same for two addresses that differ only in a number. */
export const kindOf = (path: string): string =>
  path.replace(/%[0-9a-f]{2}/gi, " ").replace(/[^/=?&#]*\d[^/=?&#]*/g, "…");

export class Screens {
  /** The ones to open, from the app's root: those that the manifest names, and then out of `left`. */
  readonly paths: string[];
  /** Linked to, and not opened. */
  readonly left = new Set<string>();
  #opened = 0;

  constructor({ manifest }: LocalApp) {
    const { screens } = (manifest.checks ?? {}) as { screens?: unknown };
    const named = Array.isArray(screens) ? screens.map(String) : [];
    this.paths = [...new Set(["", ...named].map((path) => path.replace(/^\/+/, "")))];
  }

  /** Whether the manifest names it, or a screen links to it. */
  knows = (path: string): boolean => this.paths.includes(path) || this.left.has(path);

  /** Take in what a screen links to. `root` is the app's address there. */
  add(hrefs: string[], root: string): void {
    for (const path of hrefs.map((href) => screenAt(href, root)))
      if (path !== undefined && !this.knows(path)) this.left.add(path);
  }

  /** The nearest to the root come first; of those one of each kind before a second, and numbers last. */
  #turnOf(path: string): number {
    const alike = this.paths.filter((other) => kindOf(other) === kindOf(path)).length;
    if (alike >= OF_A_KIND) return Number.POSITIVE_INFINITY;
    return 100 * path.split(/[/?&]/).length + 10 * alike + Number(kindOf(path) !== path);
  }

  /** The next one to open; `undefined` when that is all. More are found while they are opened. */
  next(): string | undefined {
    if (this.#opened === this.paths.length && this.paths.length < MOST) {
      const waiting = [...this.left].filter(
        (path) => this.#turnOf(path) < Number.POSITIVE_INFINITY
      );
      const [first] = waiting.sort((a, b) => this.#turnOf(a) - this.#turnOf(b));
      if (first !== undefined && this.left.delete(first)) this.paths.push(first);
    }
    return this.paths[this.#opened++];
  }
}
