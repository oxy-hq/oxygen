/**
 * A picture of every screen of an app, at desk and at phone width, and what
 * each screen could not load. Both widths open a screen at the same time, so a
 * call that fails is known to be of that screen.
 *
 * A screen is what has an address. What only a press shows is counted.
 */

import { join } from "node:path";
import { RUN_CLOCK } from "../checks/page-clock.js";
import { MAX_LINKS, readLinks } from "../checks/page-reads.js";
import { screenSlugs } from "../checks/screens.js";
import type { PageParts } from "../compare/shapes.js";
import { PAGE_SCRIPTS } from "../generated/page-scripts.js";
import {
  andSettle,
  type Browser,
  DESK,
  newPage,
  type Page,
  PHONE,
  type Viewport,
  withBrowser
} from "../local-app/pages.js";
import { ensureDir } from "../util/paths.js";
import type { Demo } from "./open.js";
import { listen, orGiveUp, passesOn, STANDS_STILL, stillWaiting } from "./page-tells.js";
import { Screens } from "./screens.js";
import { besides, excuse, failureOf, faultIn } from "./troubles.js";

export interface Screen {
  /** From the app's root, as a person writes it: `/orders`. */
  path: string;
  /** What is wrong with it. */
  problems: Set<string>;
  /** Worth a word, and no fault: what it did without, what it would have sent, a no of the app's own. */
  besides: Set<string>;
  /** How many parts of it no picture shows: behind a tab, a menu, a fold, a row, a list or a next page. */
  shut: number;
}

export interface Pictures {
  screens: Screen[];
  /** How many of the pictures show something that no other one does, and how many do not. */
  distinct: number;
  alike: number;
  /** How many more the app links to that were not opened. */
  left: number;
}

/** Long enough for a screen that asks one question after another. */
const SETTLE = { quietMs: 800, limitMs: 15_000 };

/** IN THE PAGE: whether the app shows less than three words, nothing to fill in, and nothing large, such as a chart. */
function showsNothing(): boolean {
  interface Shown {
    innerText?: string;
    getBoundingClientRect(): { width: number; height: number };
    querySelectorAll(selector: string): ArrayLike<Shown>;
  }
  const { document } = globalThis as unknown as {
    document: { body: Shown; querySelector(selector: string): Shown | null };
  };
  // The platform's frame around an app is there also when the app is not.
  const app = document.querySelector(".oxy-shell__main") ?? document.body;
  // biome-ignore lint/performance/useDomNodeTextContent: only what a person sees counts, not hidden text
  const words = (app.innerText ?? "").split(/\s+/).filter(Boolean).length;
  const has = (what: string, over: number) =>
    Array.from(app.querySelectorAll(what)).some((drawn) => {
      const { width, height } = drawn.getBoundingClientRect();
      return width * height > over;
    });
  return words < 3 && !has("canvas,svg,img,video", 10_000) && !has("input,select,textarea", 100);
}

/** Whether the screen that is open shows nothing of the app. */
export const isEmpty = (page: Page): Promise<boolean> => page.evaluate(showsNothing);

/** IN THE PAGE: the tabs that are off, and all that has more behind it, by the rule of `oxyc compare`. */
function countShut(): number {
  const { __oxyParts: parts } = globalThis as unknown as { __oxyParts: PageParts };
  // Each menu is a group of one there, and the app's own are among the folds.
  const tabs = parts.switches().flatMap((group) => (group.length > 1 ? group : []));
  return tabs.filter(({ on }) => !on).length + parts.folds().all;
}

const ignore = () => undefined;

const newScreen = (path: string) => ({
  path,
  problems: new Set<string>(),
  besides: new Set<string>(),
  shut: 0,
  /** How those of its calls failed that have an excuse. */
  excused: [] as string[],
  /** What it did not get and only looks another way without. */
  looks: new Set<string>()
});

/** Open every screen of the app and save the pictures in `folder`. For one it takes `limitMs` at most. */
export async function takePictures(
  demo: Demo,
  folder: string,
  onScreen: (screen: Screen) => void = ignore,
  limitMs = 60_000
): Promise<Pictures> {
  ensureDir(folder);
  const list = new Screens(demo.app);
  const screens: Screen[] = [];
  const pictures = new Map<string, string>();
  let open = newScreen("/");
  const { url } = await demo.serve({
    hear: (heard) => {
      const fault = faultIn(heard);
      if (fault) open.problems.add(fault);
      if (excuse(heard)) open.excused.push(failureOf(heard) ?? "");
      for (const line of besides(heard)) open.besides.add(line);
    }
  });

  const pageAt = async (browser: Browser, viewport: Viewport): Promise<Page> => {
    // Every screen begins at the same instant: a clock in the bar makes no two pictures differ.
    const page = await newPage(browser, {
      viewport,
      clockAt: RUN_CLOCK,
      init: PAGE_SCRIPTS.compare
    });
    listen(page, url, (kind, what) => {
      const missed = `the page needs ${what}, which it did not get`;
      if (kind === "broke" && !passesOn(what, open.excused)) open.problems.add(what);
      else if (kind === "looks") open.looks.add(missed);
      else if (kind === "needs") open.besides.add(missed);
      // After a call that failed it may be that one, written down.
      else if (open.problems.size + open.besides.size === 0) open.besides.add(what);
    });
    return page;
  };
  const take = async (page: Page, go: () => Promise<unknown>, file: string): Promise<void> => {
    const waits = await andSettle(page, go, SETTLE);
    for (const line of stillWaiting(waits, url, SETTLE.limitMs)) open.besides.add(line);
    if (await isEmpty(page)) open.problems.add("it stays empty");
    pictures.set(file, (await page.screenshot({ path: file })).toString("base64"));
    // The desk and the phone count at the same time, and the larger number holds.
    const shut = await page.evaluate(countShut);
    open.shut = Math.max(open.shut, shut);
    list.add(await page.evaluate(readLinks, MAX_LINKS), url);
  };

  await withBrowser({ dir: demo.app.dir }, async (browser) => {
    const pages = new Map<Viewport, Page>();
    const takeAt = async (view: Viewport, path: string, file: string) => {
      const page = pages.get(view) ?? (await pageAt(browser, view));
      pages.set(view, page);
      const to = (address: string) => page.goto(address, { waitUntil: "commit" });
      const go = () => to("about:blank").then(() => to(url + path));
      // A page that goes on by itself in the middle of it is looked at where it stands then.
      const work = take(page, go, file).catch(() => take(page, async () => undefined, file));
      const ended = await orGiveUp(work, limitMs).catch((error) => {
        // What has a code comes of this machine, such as a full disk, and is no fault of the page.
        if (!browser.isConnected() || "code" in error) throw error;
      });
      if (ended) return;
      open.problems.add(STANDS_STILL);
      // The next screen has a page that answers.
      pages.delete(view);
      void page.context().close().catch(ignore);
    };
    for (let path = list.next(); path !== undefined; path = list.next()) {
      open = newScreen(`/${path}`);
      const file = join(folder, screenSlugs(list.paths).get(path) as string);
      const both = [DESK, PHONE].map((view) => takeAt(view, path, `${file}.${view.name}.png`));
      await Promise.all(both);
      for (const line of open.looks) open.besides.add(line);
      screens.push(open);
      onScreen(open);
    }
  });
  const distinct = new Set(pictures.values()).size;
  return { screens, distinct, alike: pictures.size - distinct, left: list.left.size };
}
