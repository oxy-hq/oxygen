/**
 * One open page and all that was done with it.
 *
 * Every step keeps the picture the AI got back, a lighter one for the report,
 * and the words that were on the screen, so that the report can play a run and
 * mark the words a point is about.
 */

import { messageOf } from "../local-app/answers.js";
import { andSettle, type Page, type Viewport } from "../local-app/pages.js";
import { type OnScreen, textsInView } from "./in-page.js";
import { type Given, MOVES, placeOf } from "./moves.js";

/** What a screen looked like at one moment. */
export interface Look {
  /** What the AI saw. */
  png: Buffer;
  /** The same for the report, which holds a hundred of them. */
  webp: Buffer;
  texts: OnScreen[];
}

export interface Step {
  /** Counted from 1. The AI knows its picture by this number. */
  n: number;
  /** Seconds since the app was open. */
  at: number;
  /** Where on the screen the move was made, when it has a place. */
  place?: [x: number, y: number];
  /** Why, in the AI's own words. */
  why: string;
  /** What came of it. */
  look: Look;
}

/** What the AI gets back. */
export interface Shown {
  words: string;
  png?: Buffer;
}

export interface Screen {
  viewport: Viewport;
  steps: Step[];
  /** Do one move, after the one that is still being done. */
  move(name: string, given: Given): Promise<Shown>;
}

export interface ScreenOptions {
  viewport: Viewport;
  /** After so many moves the app is closed, whatever the AI still has in mind. */
  mostMoves: number;
  onStep?: (step: Step) => void;
}

/** The boxes, tabs and files a machine shows beside the page, told in words. */
function besideThePage(page: Page): () => string[] {
  const told: string[] = [];
  page.on("dialog", (box) => {
    const answer = box.type() === "prompt" ? "You leave it empty." : "You press OK.";
    told.push(`A box opens: "${box.message()}" ${answer}`);
    box.accept().catch(() => undefined);
  });
  page.on("popup", (tab) => {
    told.push("A new tab opens, outside this app. You close it again.");
    tab.close().catch(() => undefined);
  });
  page.on("download", (file) => {
    told.push(`A file is saved on your machine: ${file.suggestedFilename()}`);
    file.cancel().catch(() => undefined);
  });
  page.on("filechooser", () => {
    told.push("A window opens to pick a file from your machine. You have none, and close it.");
  });
  return () => told.splice(0);
}

const OVER = "The time is up: the app is closed. Now write down what happened.";

export async function openScreen(page: Page, options: ScreenOptions): Promise<Screen> {
  const { viewport, mostMoves, onStep } = options;
  // Playwright takes no WebP pictures; the browser does.
  const browser = await page.context().newCDPSession(page);
  // This machine may serve other things as well, and a link could lead to one.
  const { origin } = new URL(page.url());
  await page.context().route(
    ({ origin: asked }) => asked !== origin,
    (route) => route.abort()
  );
  const beside = besideThePage(page);
  const began = Date.now();
  const steps: Step[] = [];

  const lookNow = async (): Promise<Look> => {
    const png = await page.screenshot();
    const { data } = await browser.send("Page.captureScreenshot", { format: "webp", quality: 70 });
    return { png, webp: Buffer.from(data, "base64"), texts: await page.evaluate(textsInView) };
  };
  const keep = async (done: Pick<Step, "place" | "why">): Promise<Step> => {
    const look = await lookNow();
    const at = Math.round((Date.now() - began) / 1000);
    const step = { ...done, n: steps.length + 1, at, look };
    steps.push(step);
    onStep?.(step);
    return step;
  };
  const act = async (name: string, given: Given): Promise<Shown> => {
    if (steps.length > mostMoves) return { words: OVER };
    let told: unknown;
    await andSettle(page, async () => {
      told = await MOVES[name]?.act(page, given, viewport);
    }).catch((cause) => {
      told = `That did not work: ${messageOf(cause).split("\n")[0]}`;
    });
    const place = given.x === undefined ? undefined : placeOf(given);
    const { n, look } = await keep({ place, why: given.why ?? "" });
    const words = [`This is picture ${n}.`, told, ...beside()];
    return { words: words.filter((word) => typeof word === "string").join(" "), png: look.png };
  };

  await keep({ why: "Opens the app" });
  // The AI may ask for two moves at once; a hand does one after the other.
  let last: Promise<unknown> = Promise.resolve();
  const move = (name: string, given: Given): Promise<Shown> => {
    const next = last.then(() => act(name, given));
    last = next.catch(() => undefined);
    return next;
  };
  return { viewport, steps, move };
}
