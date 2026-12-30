/**
 * Which screens of an app are looked at: the ones its versions link to.
 *
 * What a page gets about by is a list of screens, and each is opened. What a
 * page is about may link to one screen per item; of those, two are opened and
 * the rest are said to be left out.
 */

import { counted } from "./names.js";
import type { Both, Link } from "./shapes.js";

export interface Screen {
  /** Its address, from the app's root and empty for the root itself. */
  path: string;
  /** Whether each version has it. */
  isIn: Both<boolean>;
}

export interface LeftOut {
  /** What its addresses look like: `items/…`. */
  like: string;
  count: number;
}

/** A large app has twenty screens, and one for each item of a few lists besides. */
const MOST = 30;
/** Of the screens under one address, as one for each item of a list. */
const OF_A_KIND = 2;
/** Of those right under the root, which are seldom all alike. */
const AT_THE_TOP = 8;

/** Not a screen: a server function, the runtime's own addresses, a file. */
const NO_SCREEN = /^(?:fn|__oxy|assets)(?:\/|$)|\.(?!html?$)[a-z0-9]{1,8}$/i;

/** The app's own address of a link, or `undefined` when it leads elsewhere. */
function screenAt(path: string, base: string): string | undefined {
  if (`${path}/` === base) return "";
  if (!path.startsWith(base)) return undefined;
  const inside = path.slice(base.length).replace(/^#!?\/$|[/?]+$/g, "");
  return NO_SCREEN.test(inside.split(/[?#]/)[0] ?? "") ? undefined : inside;
}

/** The same for every item of a list: `items/…`, `orders?store=…`. */
const kindOf = (path: string): string =>
  path.includes("?") ? path.replace(/=[^&#]*/g, "=…") : path.replace(/[^/#]*$/, "…");

const mostOf = (kind: string): number => (/^(?:#!?\/)?…$/.test(kind) ? AT_THE_TOP : OF_A_KIND);

interface Known {
  label: string;
  /** Whether a version gets about by it. */
  nav: boolean;
  /** Whether each version links to it. */
  by: Both<boolean>;
  isOpened: boolean;
}

export function screenList(base: string, appName: string) {
  const root: Known = { label: appName, nav: true, by: [true, true], isOpened: false };
  const known = new Map([["", root]]);

  const learn = ({ path: address, label, nav }: Link, version: 0 | 1): void => {
    const path = screenAt(address, base);
    if (path === undefined) return;
    const one = known.get(path) ?? { label: "", nav: false, by: [false, false], isOpened: false };
    known.set(path, {
      ...one,
      // A link in a text may say `See more`. What an app gets about by has the name of the screen.
      label: nav || one.label === "" ? label || one.label : one.label,
      nav: one.nav || nav,
      by: version === 0 ? [true, one.by[1]] : [one.by[0], true]
    });
  };

  /** What is not opened yet and may be: enough of a kind say what the others are like. */
  const waiting = (): Screen[] => {
    const all = [...known].map(([path, one]) => ({ path, kind: kindOf(path), ...one }));
    const inText = all.filter(({ nav }) => !nav);
    const opened = counted(inText.filter((one) => one.isOpened).map(({ kind }) => kind));
    const kinds = ([0, 1] as const).map(
      (version) => new Set(inText.filter(({ by }) => by[version]).map(({ kind }) => kind))
    );
    // The other version may have no row for this item today, and has the screen all the same.
    const isIn = ({ by, nav, kind }: (typeof all)[number], version: 0 | 1): boolean =>
      by[version] || (!nav && mostOf(kind) === OF_A_KIND && kinds[version]?.has(kind) === true);
    return all
      .filter(({ nav, kind }) => nav || (opened.get(kind) ?? 0) < mostOf(kind))
      .filter(({ isOpened }) => !isOpened)
      .sort((a, b) => Number(b.nav) - Number(a.nav))
      .map((one) => ({ path: one.path, isIn: [isIn(one, 0), isIn(one, 1)] }));
  };

  return {
    /** Take in what a screen links to. */
    add: ([before, after]: Both<Link[]>): void => {
      for (const link of before) learn(link, 0);
      for (const link of after) learn(link, 1);
    },
    /** The next screen to open; `undefined` when all have been. What both versions have comes first. */
    next: (): Screen | undefined => {
      if ([...known.values()].filter(({ isOpened }) => isOpened).length >= MOST) return undefined;
      const screens = waiting();
      const next = screens.find(({ isIn }) => isIn[0] && isIn[1]) ?? screens[0];
      if (next) known.set(next.path, { ...(known.get(next.path) as Known), isOpened: true });
      return next;
    },
    /** What the app itself calls a screen, as far as its pages have said it. */
    labelOf: (path: string): string => known.get(path)?.label || path,
    /** The first screen is linked to at another address, too, and has its name there. */
    isRootAt: (path: string): void => {
      const now = known.get("") ?? root;
      const label = known.get(path)?.label || appName;
      if (now.label === appName) known.set("", { ...now, label });
    },
    /** What was linked to and is not opened. */
    leftOut: (): LeftOut[] => {
      const left = [...known].flatMap(([path, { isOpened }]) => (isOpened ? [] : [kindOf(path)]));
      return [...counted(left)].map(([like, count]) => ({ like, count }));
    }
  };
}
