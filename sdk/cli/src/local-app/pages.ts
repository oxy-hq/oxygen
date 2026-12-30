/**
 * The browser a locally served app is opened in.
 *
 * It finds no host but this machine, whatever the page asks for, and it holds
 * nothing of the person's: a fresh profile, and none of the credentials in the
 * environment. It is Playwright's Chromium when there is one and the Google
 * Chrome of the machine otherwise, so nobody downloads a browser to look at a
 * page.
 */

import type { Browser, BrowserContext, LaunchOptions, Page, Request } from "playwright-core";
import { browserEnv } from "../checks/browser-env.js";
import { VIEWPORTS, type Viewport } from "../checks/loads-target.js";
import { startDateAt } from "../checks/page-clock.js";
import { loadChromium } from "../checks/playwright.js";
import { CliError, ExitCode } from "../util/errors.js";
import { loadTool, PLAYWRIGHT } from "./tools.js";

export type { Browser, Page, Viewport };

export const [DESK, PHONE] = VIEWPORTS;

type Chromium = { launch(options: LaunchOptions): Promise<Browser> };

/** Every name and address but this machine's own is not found. */
const LOCAL_ONLY = [
  "--host-resolver-rules=MAP 127.0.0.1 127.0.0.1, MAP * ~NOTFOUND",
  "--no-proxy-server",
  "--force-webrtc-ip-handling-policy=disable_non_proxied_udp"
];

/** The Playwright the app or its repository already has, or else `oxyc`'s own copy. */
async function chromiumFor(dir: string): Promise<Chromium> {
  try {
    return (await loadChromium(dir)) as unknown as Chromium;
  } catch {
    return (await loadTool<{ chromium: Chromium }>(PLAYWRIGHT)).chromium;
  }
}

async function launch(chromium: Chromium): Promise<Browser> {
  const options: LaunchOptions = { args: LOCAL_ONLY, env: browserEnv(process.env) };
  try {
    return await chromium.launch(options);
  } catch (cause) {
    if (!/Executable doesn't exist|playwright install/i.test(String(cause))) throw cause;
  }
  try {
    return await chromium.launch({ ...options, channel: "chrome" });
  } catch (cause) {
    throw new CliError("no browser to open the app in", {
      code: ExitCode.FAILURE,
      detail: String(cause).split("\n")[0],
      remedy: "install Google Chrome, or run `npx playwright install chromium`"
    });
  }
}

/**
 * Open a browser, do `work` with it, and close it whatever happens. `dir` is
 * where a Playwright is looked for first: the app's folder.
 */
export async function withBrowser<T>(
  { dir }: { dir: string },
  work: (browser: Browser) => Promise<T>
): Promise<T> {
  const browser = await launch(await chromiumFor(dir));
  try {
    return await work(browser);
  } finally {
    await browser.close().catch(() => undefined);
  }
}

export interface PageOptions {
  viewport?: Viewport;
  /** The instant the page's clock starts at; it then runs. The machine's own when absent. */
  clockAt?: number;
  /** Source text run in the page before its own scripts. */
  init?: string;
  /** Picture pixels per CSS pixel. */
  scale?: number;
}

/** A service worker would answer in place of this server. An app that has one finds it on its way. */
const NO_WORKER =
  "if (self.ServiceWorkerContainer) ServiceWorkerContainer.prototype.register = () => new Promise(() => undefined)";

/** One page of its own profile, in one time zone and language wherever this runs. */
export async function newPage(browser: Browser, options: PageOptions = {}): Promise<Page> {
  const { viewport = DESK, clockAt, init, scale = 1 } = options;
  const context: BrowserContext = await browser.newContext({
    viewport: { width: viewport.width, height: viewport.height },
    deviceScaleFactor: scale,
    isMobile: viewport.mobile,
    hasTouch: viewport.mobile,
    locale: "en-US",
    timezoneId: "America/Los_Angeles",
    reducedMotion: "reduce"
  });
  await context.addInitScript({ content: NO_WORKER });
  if (clockAt !== undefined) await context.addInitScript(startDateAt, clockAt);
  if (init !== undefined) await context.addInitScript({ content: init });
  return context.newPage();
}

/** How a screen is waited for: until nothing on it has changed for a moment. */
export interface Settle {
  /** For this long nothing may change. */
  quietMs?: number;
  /** After this long it is taken as it is. */
  limitMs?: number;
  /** A page that answers nothing for so long never will. */
  longestMs?: number;
}

/** `work`, unless it takes longer than this: then it fails with what `late` says. */
async function inTime<T>(work: Promise<T>, ms: number, late: () => Error): Promise<T> {
  let timer: NodeJS.Timeout | undefined;
  const limit = new Promise<never>((_, fail) => {
    timer = setTimeout(() => fail(late()), ms);
  });
  try {
    return await Promise.race([work, limit]);
  } finally {
    clearTimeout(timer);
  }
}

/** Nothing here can stop such a page, and a customer's browser could not either. */
const neverAnswers = (page: Page): Error =>
  new CliError("the page never answers: its own code goes round for ever", {
    code: ExitCode.FAILURE,
    hint: page.url()
  });

/** What a person would see change: the words, how much there is, where it ends. */
const LOOK = `(() => {
  const body = document.body;
  return body ? body.innerText.length + ":" + body.getElementsByTagName("*").length + ":" + body.scrollHeight : "";
})()`;

const POLL_MS = 50;

/** Requests a page has sent and not heard back about, and the addresses of those sent before `then`. */
function openRequests(page: Page) {
  const open = new Map<Request, number>();
  const sent = (request: Request) => void open.set(request, Date.now());
  const heard = (request: Request) => void open.delete(request);
  page.on("request", sent);
  page.on("requestfinished", heard);
  page.on("requestfailed", heard);
  return {
    count: () => open.size,
    before: (then: number) => [...open].filter(([, at]) => at < then).map(([one]) => one.url()),
    stop: () => {
      page.off("request", sent);
      page.off("requestfinished", heard);
      page.off("requestfailed", heard);
    }
  };
}

/** Do `act`, then wait until its answers are in and the page has stopped changing, or tell which never came. */
export async function andSettle(
  page: Page,
  act: () => Promise<unknown>,
  { quietMs = 200, limitMs = 8_000, longestMs = 30_000 }: Settle = {}
): Promise<string[] | undefined> {
  const requests = openRequests(page);
  const until = Date.now() + limitMs;
  try {
    // Opening a page may take a minute, and then it fails by itself.
    await inTime(act(), 3 * longestMs, () => neverAnswers(page));
    let look = "";
    let since = Date.now();
    while (Date.now() < until) {
      const asked = page.evaluate<string>(LOOK).catch(() => "");
      const now = await inTime(asked, longestMs, () => neverAnswers(page));
      if (now !== look || requests.count() > 0) since = Date.now();
      else if (now !== "" && Date.now() - since >= quietMs) return;
      look = now;
      await page.waitForTimeout(POLL_MS);
    }
    // A page that asks again and again has a request open at any moment, and waits for none.
    return requests.before(until - limitMs / 2);
  } finally {
    requests.stop();
  }
}

/** Open `url` and wait until the screen is there, as {@link andSettle} does. */
export async function openAt(page: Page, url: string, settle?: Settle) {
  // Two addresses that differ after the # are one page to a browser, and it would not load again.
  await page.goto("about:blank");
  return andSettle(page, () => page.goto(url, { waitUntil: "load" }), settle);
}
