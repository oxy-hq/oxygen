/**
 * A hand on one open page: it opens a screen, presses one thing or fills one
 * field, waits until all that comes of it is there, and tells what came.
 *
 * Every screen is opened in a browser that remembers nothing. The hand never
 * leaves the app: a new window is closed, a file is let go, and a box of the
 * browser's own ("leave this page?") is answered yes.
 */

import { PAGE_SCRIPTS } from "../../generated/page-scripts.js";
import { isStored } from "../../local-app/files.js";
import { andSettle, type Browser, DESK, newPage, type Page, PHONE } from "../../local-app/pages.js";
import type { ServedApp } from "../../local-app/serve.js";
import type { Demo } from "../open.js";
import {
  calledAt,
  listen,
  orGiveUp,
  STANDS_STILL,
  stillWaiting,
  type Tells
} from "../page-tells.js";
import { isEmpty } from "../shots.js";
import type { Heard } from "../troubles.js";
import type { Control, PressPage } from "./parts.js";

/** One thing that was pressed, or filled with `value`. */
export type Step = { control: Control; value?: string };

/**
 * What a page tells of by itself: every call that was answered, and what it still
 * waits for; what goes wrong in it; and what came next to it, such as a file, a
 * window, or the words of a box of the browser's own.
 */
type Told = Record<Tells | "said" | "waits", string[]> & { heard: Heard[] };
const nothing = (): Told => ({
  heard: [],
  broke: [],
  wrote: [],
  needs: [],
  looks: [],
  said: [],
  waits: []
});

/** What a page shows: all things on it, its words, and how often anything has happened there. */
type Look = { all?: Control[]; words?: string; count?: number };

/** All that came of one act: what the page told of by itself, and what it shows now and did not before. */
function cameOf(told: Told, was: Look, is: Look, step?: Step) {
  const { heard, said } = told;
  const { all = [], words = "" } = is;
  const now = all.find(({ id }) => id === step?.control.id);
  // All that is there now. What says the same as what was pressed is another thing, when it asks back.
  const ids = was.all?.map(({ id }) => id);
  const there = all.filter(({ id, says }) => says !== step?.control.says || !ids?.includes(id));
  // Whether the page says something else, and whether a person can notice anything at all.
  const isSaid = (was.words ?? "") !== [words, ...said].join("\n").trim();
  const isSeen = isSaid || is.count !== was.count || heard.length > 0;
  return { ...told, step, now, there, isSaid, isSeen };
}
export type Came = ReturnType<typeof cameOf>;

/** A screen is there when nothing on it has moved for so long; what a press does comes sooner. */
const OPENING = { quietMs: 600, limitMs: 15_000 };
/** A function may take ten seconds, and what it says then belongs to the press that asked it. */
const PRESSING = { quietMs: 100, limitMs: 20_000 };

const ignore = () => undefined;

/** Nothing is left on the page. With `why`, which the page told of by itself, that is one fault. */
const gone = (why?: string): string =>
  `${why ? `${why}, and` : "the page is empty:"} the app is gone`;

/** Take down what comes next to `page`, in what `came` is at that moment. */
function listenBeside(page: Page, root: string, came: () => Told): void {
  const say = (what: string) => came().said.push(what);
  page.on("dialog", (box) => say(box.message()) && box.accept("Sample").catch(ignore));
  page.on("download", () => say("a file"));
  page.on("popup", (tab) => say("a window") && tab.close().catch(ignore));
  page.on("filechooser", () => say("asks for a file"));
  page.context().on("request", (request) => {
    const url = request.url();
    // What the page has made itself is a file of its own.
    const isIn = `${url}/`.startsWith(root) || /^(?:blob|data):/.test(url) || isStored(url);
    const at = url.replace(new URL(root).origin, "");
    if (!isIn && request.isNavigationRequest()) say(`leads out of the app: ${at}`);
  });
}

/** Put something into a field, as a person does: into it, and on to the next. */
async function fill(page: Page, step: Step, value: string): Promise<void> {
  const at = await page.evaluateHandle(`window.__oxyPress.element(${step.control.id})`);
  const field = at.asElement();
  // A choice takes no text. What takes neither stands as it did, and that says nothing of the app.
  const choose = () => field?.selectOption(value, { timeout: 1_000 });
  const isLeft = () => void Object.assign(step, { value: step.control.state });
  await field?.fill(value, { timeout: 1_000 }).catch(choose).catch(isLeft);
  await page.keyboard.press("Tab");
}

export class Hand {
  #came = nothing();
  #served?: ServedApp;
  page!: Page;
  /** The app's address on this page. */
  root = "";
  isPhone = false;
  /** All that was done on this page, one thing after another. */
  done: Step[] = [];
  /** The page answers nothing any more. */
  isStuck = false;

  constructor(
    readonly browser: Browser,
    readonly demo: Demo,
    /** Takes down every function that is asked for. */
    readonly asked: Set<string>
  ) {}

  /** What has not ended after half a minute is given up, and the page with it. */
  async #inTime<T>(work: Promise<T>): Promise<T | undefined> {
    const ended = await orGiveUp(work);
    this.isStuck ||= !ended;
    return ended?.is;
  }

  /** Ask the page: `page/press.ts` answers. */
  async ask<K extends keyof PressPage>(what: K, ...given: Parameters<PressPage[K]>) {
    const asked = `window.__oxyPress.${what}(${given.map((one) => JSON.stringify(one)).join()})`;
    const ask = () => this.page.evaluate(asked) as Promise<Awaited<ReturnType<PressPage[K]>>>;
    // A page that is just loading another one cannot answer. The other one can, or the one after it.
    return this.isStuck ? undefined : this.#inTime(ask().catch(ask).catch(ask));
  }

  /**
   * The clock put on, by more than a field waits until the typing is over. The windows that the page
   * has opened have the same one: while one of them is being shut it fails.
   */
  #on = () => this.page.clock.fastForward(1_500);
  /** What waits for a moment to pass begins now, once the page had a frame to take an act in. */
  #now = () => this.ask("happened").then(this.#on).catch(this.#on);

  /** Do `act`, and wait for all that it leads to. */
  #settle = async (act: () => Promise<unknown>, how = PRESSING) => {
    const waits = await this.#inTime(andSettle(this.page, () => act().then(this.#now), how));
    this.#came.waits.push(...stillWaiting(waits, this.root, how.limitMs));
  };

  #look = async (): Promise<Look> => {
    const asked = [this.ask("list"), this.ask("words"), this.ask("happened")] as const;
    const [all, words, count] = await Promise.all(asked);
    return { all, words, count };
  };

  /** Do `act`, and tell all that came of it; `step` is absent when a screen was only opened. */
  async #after(act: () => Promise<unknown>, step?: Step): Promise<Came> {
    const was = step ? await this.#look() : {};
    // What was filled in just now may have changed its words: `Save 1 order`, `Save 2 orders`.
    if (step) step.control = was.all?.find(({ id }) => id === step.control.id) ?? step.control;
    this.#came = nothing();
    await act();
    const is = await this.#look();
    const { broke, said } = this.#came;
    // Back, on the first page there is, leads to an empty one of the browser's own.
    const isGone = was.words && !is.words && !said.length && this.page.url() !== "about:blank";
    if (this.isStuck) broke.push(STANDS_STILL);
    else if (isGone) broke[0] = gone(broke[0]);
    return cameOf(this.#came, was, is, step);
  }

  /** Open a screen as its address opens it, for somebody who was never there. */
  async open(path: string, isPhone: boolean) {
    void this.page?.context().close().catch(ignore);
    void this.#served?.close();
    const viewport = isPhone ? PHONE : DESK;
    const page = await newPage(this.browser, { viewport, init: PAGE_SCRIPTS.press });
    // What an earlier page has asked is answered to nobody.
    const came = () => (page === this.page ? this.#came : nothing());
    const hear = (heard: Heard) => came().heard.push(heard);
    this.#served = await this.demo.serve({ hear });
    const { url } = this.#served;
    await page.clock.install();
    Object.assign(this, { page, root: url, isPhone, done: [], isStuck: false });
    listen(page, url, (kind, what) => came()[kind].push(what));
    listenBeside(page, url, came);
    page.context().on("request", (one) => this.asked.add(calledAt(one.url(), url) ?? ""));
    // A picture that never comes is no reason to wait for the whole of it.
    const go = () => page.goto(url + path, { waitUntil: "commit" });
    const all = await this.#after(() => this.#settle(go, OPENING));
    if (!all.broke.length && (await isEmpty(page))) all.broke.push(`/${path} stays empty`);
    return all;
  }

  /** Take back a step that has led to another address. */
  back = async () =>
    this.done.pop() && this.#settle(() => this.page.goBack({ timeout: 2_000 }).catch(ignore));

  /** It as it is on the page now: off, or with nothing over it that Escape would not shut. */
  async find(one?: Control, tries = 2): Promise<Control | undefined> {
    const here = (await this.ask("list"))?.find(({ key }) => key === one?.key);
    if (!here || (here.off && here.turn < 90) || (await this.ask("placeOf", here.id))) return here;
    await this.#settle(() => this.page.keyboard.press("Escape"));
    return tries > 1 ? this.find(one, tries - 1) : undefined;
  }

  async #press(id: number): Promise<void> {
    const at = await this.ask("placeOf", id);
    if (!at) return;
    if (this.isPhone) return this.page.touchscreen.tap(...at);
    // A mouse comes to rest on a thing first, and some say something then.
    await this.page.mouse.move(...at);
    await this.#now();
    return this.page.mouse.click(...at);
  }

  /** Press a thing, or put `value` into it. */
  async use(control: Control, value?: string): Promise<Came> {
    const { id, kind } = control;
    const put = kind === "field" ? (value ?? (await this.ask("valueFor", id))) : undefined;
    const step = { control, value: put };
    this.done.push(step);
    const act = () => (put === undefined ? this.#press(id) : fill(this.page, step, put));
    return this.#after(() => this.#settle(act), step);
  }
}
