/**
 * One version of an app, open in a browser: go to a screen, read it, press one
 * of its switches, take its picture.
 */

import { PAGE_SCRIPTS } from "../generated/page-scripts.js";
import { andSettle, type Browser, newPage, type Page, type Viewport } from "../local-app/pages.js";
import type { Both, Link, PageParts, Picture, Switch } from "./shapes.js";
import type { Spot } from "./spot.js";

/** Do the same with both versions at once. */
export async function both<T, V extends Viewer>(
  viewers: Both<V>,
  act: (viewer: V, at: 0 | 1) => Promise<T>
): Promise<Both<T>> {
  return Promise.all([act(viewers[0], 0), act(viewers[1], 1)]);
}

export interface Viewer {
  /** Open the screen at `path` as a person who has just come to it would see it, its lists shown whole. */
  open(path: string): Promise<void>;
  read(): Promise<Spot[]>;
  links(): Promise<Link[]>;
  switches(): Promise<Switch[][]>;
  /** Press a switch of the list asked for last. `false` when it could not be pressed. */
  press(id: number): Promise<boolean>;
  /** How many parts of the screen stay shut, as those behind the rows of its lists. */
  folded(): Promise<number>;
  /** The screen from its top to `down`, or as far as a picture goes. */
  picture(down: number): Promise<Picture>;
  /** What the app's own code stopped at since this was last asked. */
  stops(): string[];
  /** Whether the screen was still changing after all the time it was given. */
  isRestless(): boolean;
}

export interface ViewerOptions {
  /** The app's root, as it is served. */
  url: string;
  viewport: Viewport;
  /** Picture pixels per CSS pixel. */
  scale?: number;
  /** The instant every page's clock starts at. */
  clock: number;
}

/** How far down a picture goes, in CSS pixels: twice this is about as far as a WebP can. */
const TALLEST = 8_000;
/** WebP at this quality keeps small digits sharp at a third of a PNG's size. */
const FORMAT = { format: "webp", quality: 72 } as const;
/** A machine that is busy with other things may need this long for a page. */
const LONGEST_MS = 60_000;
/** A page that did not come to rest in that time is not given as much again. */
const AFTERWARDS_MS = 8_000;
/** A control that moves, or that something comes over, is not waited for longer. */
const PRESS_MS = 2_000;
/** What a press or another size changes is there at once, or asks for data and is waited for. */
const AT_ONCE_MS = 90;
/** `Show 20 more` may be there again after it was pressed. */
const FOLD_ROUNDS = 3;
/** So far above or before a page nobody can scroll: there a chart measures its texts, one after the other. */
const OFF_THE_PAGE = -5_000;

/** The same page draws the same numbers from chance each time it is opened. */
const SAME_CHANCE = `(() => {
  let seed = 1;
  Math.random = () => {
    seed = (seed * 16807) % 2147483647;
    return seed / 2147483647;
  };
})();`;

/** What the app itself keeps in the browser, as the period that was chosen last. */
const KEPT = "JSON.stringify([localStorage, sessionStorage])";
const keepOnly = (kept: string): string => `[localStorage, sessionStorage].forEach((store, at) => {
  store.clear();
  Object.assign(store, ${kept}[at]);
})`;

/** Asks what `page/compare.ts` put on the page. */
const ask = <K extends Exclude<keyof PageParts, "control">>(page: Page, what: K) =>
  page.evaluate(`window.__oxyParts.${what}()`) as Promise<Awaited<ReturnType<PageParts[K]>>>;

export async function openViewer(
  browser: Browser,
  { url, viewport, clock, scale = 1 }: ViewerOptions
): Promise<Viewer> {
  const init = SAME_CHANCE + PAGE_SCRIPTS.spots + PAGE_SCRIPTS.compare;
  const page = await newPage(browser, { viewport, scale, clockAt: clock, init });
  // The two pages are never read at the same moment, and `12 seconds ago` is not a change.
  await page.clock.setFixedTime(clock);
  page.setDefaultNavigationTimeout(LONGEST_MS);
  let stops: string[] = [];
  let isRestless = false;
  let limitMs = LONGEST_MS;
  let kept: string | undefined;
  page.on("pageerror", (error) => stops.push(error.message.split("\n")[0] ?? ""));

  /**
   * Two pages that are read too early are the same: both say nothing yet. So a
   * page is waited for however busy the machine is, and one that never comes to
   * rest is told of.
   */
  const andRest = async (act: () => Promise<unknown>, quietMs?: number): Promise<void> => {
    const until = Date.now() + limitMs;
    const actAndDraw = async () => {
      await act();
      // A page may put off what takes long to draw, and looks at rest until it does.
      await ask(page, "idle").catch(() => undefined);
    };
    await andSettle(page, actAndDraw, { quietMs, limitMs });
    if (Date.now() < until) return;
    isRestless = true;
    limitMs = AFTERWARDS_MS;
  };

  /** Make the window as tall as what is in it, so a picture has all of it. */
  const grow = async (): Promise<void> => {
    for (let tries = 0; tries < 2; tries += 1) {
      const height = Math.min(TALLEST, await ask(page, "height"));
      if (height <= (page.viewportSize()?.height ?? 0)) return;
      await andRest(() => page.setViewportSize({ width: viewport.width, height }), AT_ONCE_MS);
    }
  };

  const click = async (id: number): Promise<boolean> => {
    const handle = await page.evaluateHandle(`window.__oxyParts.control(${id})`);
    const control = handle.asElement();
    if (!control) return false;
    const list = await control.$("xpath=ancestor::select");
    try {
      await andRest(async () => {
        if (list) await list.selectOption(control, { timeout: PRESS_MS });
        else await control.click({ timeout: PRESS_MS });
        // Off the control again: what a page shows under the pointer is not on the screen.
        await page.mouse.move(viewport.width - 1, 1);
      }, AT_ONCE_MS);
    } catch {
      // It lies under something else, or is gone: the caller says that nobody looked behind it.
      return false;
    }
    await grow();
    return true;
  };

  /** Show the rest of each list, and what is in sections that are shut. */
  const unfold = async (): Promise<void> => {
    // One that never comes to rest would be waited for after each of them.
    for (let round = 0; round < FOLD_ROUNDS && !isRestless; round += 1) {
      const { ids } = await ask(page, "folds");
      if (ids.length === 0) return;
      for (const id of ids) {
        const layers = await ask(page, "layers");
        await click(id);
        // A menu or a hint is no part of the screen, and lies over what is pressed next.
        if ((await ask(page, "layers")) > layers) {
          await andRest(() => page.keyboard.press("Escape"), AT_ONCE_MS);
        }
      }
    }
  };

  /** A page without an address of its own has nowhere to keep anything. */
  const ofStorage = (script: string) =>
    page.evaluate(script).catch(() => undefined) as Promise<string | undefined>;

  return {
    open: async (path) => {
      // A new page each time, with what the app kept when it was first opened: it would show what
      // was pressed before, and one version may have had a switch pressed that the other lacks.
      if (kept !== undefined) await ofStorage(keepOnly(kept));
      await page.goto("about:blank");
      await page.setViewportSize({ width: viewport.width, height: viewport.height });
      isRestless = false;
      await andRest(() => page.goto(url + path, { waitUntil: "load" }));
      kept ??= await ofStorage(KEPT);
      await grow();
      await unfold();
    },
    read: async () => (await ask(page, "read")).filter(({ y }) => y > OFF_THE_PAGE),
    links: () => ask(page, "links"),
    switches: () => ask(page, "switches"),
    press: async (id) => {
      const isPressed = await click(id);
      if (isPressed) await unfold();
      return isPressed;
    },
    folded: async () => (await ask(page, "folds")).all,
    picture: async (down) => {
      const size = page.viewportSize() ?? { width: 0, height: 0 };
      // Never less than a person sees when the screen opens: a strip of it says nothing.
      const height = Math.min(size.height, Math.ceil(Math.max(down, viewport.height)));
      const session = await page.context().newCDPSession(page);
      await ask(page, "still");
      const clip = { x: 0, y: 0, width: size.width, height, scale: 1 };
      const { data } = await session.send("Page.captureScreenshot", { ...FORMAT, clip });
      await session.detach();
      return { url: `data:image/webp;base64,${data}`, width: size.width, height };
    },
    stops: () => {
      const since = [...new Set(stops)];
      stops = [];
      return since;
    },
    isRestless: () => isRestless
  };
}
