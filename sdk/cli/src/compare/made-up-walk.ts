/** Two made-up versions of an app for the tests, and a walk through them: what a browser would show, without one. */

import type { Compared } from "./compare.js";
import { type Cells, tableOf } from "./made-up-screen.js";
import type { Link } from "./shapes.js";
import type { Spot } from "./spot.js";
import { summaryOf } from "./summary.js";
import type { Viewer } from "./viewer.js";
import { type Walk, walkBoth } from "./walk.js";

export interface MadeUpScreen {
  /** What the screen says behind each of its switches, first the one that is on when it opens. */
  views: Record<string, Spot[]>;
  /** Other switches, that change nothing of what it says. */
  sorting?: string[];
  /** The switches that one of its views alone has, and what it says behind each. */
  inside?: Record<string, Record<string, Spot[]>>;
  /** Addresses from the app's root that it gets about by, each with its label. */
  links?: Record<string, string>;
  /** What its code stops at when it opens. */
  stops?: string[];
  /** What it shows when it is opened for the first time: a page that is still being drawn. */
  atFirst?: Spot[];
  /** It never stops changing. */
  restless?: boolean;
  /** What the first view opens lies over the switch to the second until the screen is opened anew. */
  covers?: readonly [shown: string, covered: string];
}

/** The screens of a version, by their address. */
export type MadeUpApp = Record<string, MadeUpScreen>;

export const BASE = "/customer-apps/corner-shop/order-plan/";

/** `done` has what was done, in order: `open notes`, `press China`, `picture 900`. */
export function madeUpViewer(app: MadeUpApp): Viewer & { done: string[] } {
  const done: string[] = [];
  let screen: MadeUpScreen = { views: { "": [] } };
  let [view, inner] = ["", ""];
  let sorted = "";
  let isFirst = false;
  let covered = "";
  const stops: string[] = [];
  const labels = () => Object.keys(screen.views);
  const inside = () => screen.inside?.[view] ?? {};
  const switches = () => [...labels(), ...(screen.sorting ?? []), ...Object.keys(inside())];
  return {
    done,
    open: async (path) => {
      isFirst = !done.includes(`open ${path}`);
      done.push(`open ${path}`);
      screen = app[path] ?? { views: { "": [] } };
      [view, inner] = [labels()[0] ?? "", ""];
      sorted = screen.sorting?.[0] ?? "";
      covered = "";
      stops.push(...(screen.stops ?? []));
    },
    read: async () => (isFirst && screen.atFirst) || (inside()[inner] ?? screen.views[view] ?? []),
    links: async () =>
      Object.entries(screen.links ?? {}).map(
        ([path, label]): Link => ({ path: BASE + path, label, nav: true })
      ),
    switches: async () =>
      [labels(), screen.sorting ?? [], Object.keys(inside())]
        .filter((group) => group.length > 1)
        .map((group) =>
          group.map((label) => ({
            label,
            on: label === view || label === sorted,
            id: switches().indexOf(label)
          }))
        ),
    press: async (id) => {
      const label = switches()[id] ?? "";
      if (label === covered) return false;
      if (labels().includes(label)) view = label;
      else if (label in inside()) inner = label;
      else sorted = label;
      if (view === screen.covers?.[0]) covered = screen.covers[1];
      done.push(`press ${label}`);
      return true;
    },
    folded: async () => 0,
    picture: async (down) => {
      done.push(`picture ${view}`.trim());
      return { url: `data:image/webp;base64,${view}`, width: 1440, height: Math.min(900, down) };
    },
    stops: () => stops.splice(0),
    isRestless: () => screen.restless ?? false
  };
}

/** Walk through two versions; on a phone each shows what it shows at a desk when `phones` is absent. */
export async function walked(
  before: MadeUpApp,
  after: MadeUpApp,
  phones: readonly [MadeUpApp, MadeUpApp] = [before, after]
): Promise<Walk & { old: string[]; now: string[] }> {
  const [old, now] = [madeUpViewer(before), madeUpViewer(after)];
  const viewers = {
    desk: [old, now],
    phone: [madeUpViewer(phones[0]), madeUpViewer(phones[1])]
  } as const;
  const walk = await walkBoth(viewers, { basePath: BASE, name: "Order plan" });
  return { ...walk, old: old.done, now: now.done };
}

export const ORDERS: Cells[] = [
  { Item: "CS-1001", "Order qty": ["1,512", "from 1,501"], "Est. cost": "$6,804", Status: "Late" },
  { Item: "CS-1002", "Order qty": ["300", "from 288"], "Est. cost": "$2,700", Status: "Covered" },
  { Item: "CS-1003", "Order qty": ["240", "from 233"], "Est. cost": "$1,680", Status: "Covered" }
];

/** The first item's order comes down, the second is called something else, the third is gone. */
export const FEWER: Cells[] = [
  { Item: "CS-1001", "Order qty": ["1,308", "from 1,296"], "Est. cost": "$5,886", Status: "Late" },
  { Item: "CS-1002", "Order qty": ["300", "from 288"], "Est. cost": "$2,700", Status: "Later" }
];

/** What comparing two versions of a list finds. */
export async function comparedWith(before: Cells[], after: Cells[]): Promise<Compared> {
  const appWith = (cells: Cells[]): MadeUpApp => ({
    "": { views: { "": tableOf(cells) }, links: { stock: "Stock" } },
    stock: { views: { "": tableOf([{ Item: "Bamboo tray", Stock: "42" }]) } }
  });
  const walk = await walked(appWith(before), appWith(after));
  const comparison = {
    app: "Order plan",
    before: { name: "origin/main (1a2b3c4)", commit: "1a2b3c4d" },
    after: { name: "what is in this folder", commit: null },
    above: [],
    leftSources: [],
    broken: [],
    screens: walk.screens.map(summaryOf),
    newScreens: [],
    goneScreens: [],
    notes: ["the data model changed too"]
  };
  return { comparison, walk };
}
