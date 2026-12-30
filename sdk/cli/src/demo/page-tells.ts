/** What an open page tells of what goes wrong in it. Every way to look at an app goes by this. */

import { callAt } from "../local-app/calls.js";
import type { Page } from "../local-app/pages.js";
import { listed } from "./troubles.js";

/** Whether an error comes out of the app at `root`, and not out of what a browser is driven with. */
export const isAppsOwn = ({ stack = "" }: Error, root: string): boolean =>
  !/^\s+at /m.test(stack) || stack.includes(root);

/** What an app writes down when a part of it broke, and it shows something else in its place. */
const A_BUG = /\b(?:(?:Type|Reference|Range)Error: |Error: (?=Minified React error))/;
/** Another host was asked, or the page gave up a call by itself: nobody sees any of it. */
const NO_BUG =
  /^Failed to fetch(?: dynamically imported module: \w+:\/\/(?!127\.0\.0\.1:).*)?$|\baborted\b/i;
/** How the browser says that a page wanted something of another host: `the font 'https://…'`. */
const ELSEWHERE =
  /\b(\w+)\s+'\w+:\/\/([^/']+)[^']*'.* violates the following Content Security Policy/;
/** Without these a page only looks another way: `looks`, and not `needs`. */
const LOOKS = ["font", "image", "stylesheet"];

/** It broke; it wrote down an error, and may well do without; it did not get something of a host. */
export type Tells = "broke" | "wrote" | "needs" | "looks";

export function listen(page: Page, root: string, tell: (kind: Tells, what: string) => void): void {
  const say = (kind: Tells, text: string, how: string) => {
    const error = text.replace(/^\w*Error: |\n.*/gs, "");
    if (!NO_BUG.test(error)) tell(kind, `the page ${how}: ${error}`);
  };
  page.on("pageerror", (error) => isAppsOwn(error, root) && say("broke", error.message, "breaks"));
  page.on("console", (line) => {
    const text = line.type() === "error" ? line.text() : "";
    const [, what = "", host] = ELSEWHERE.exec(text) ?? [];
    // An app has words of its own before the error: `The chart broke: TypeError: …`.
    const [, error] = text.split(A_BUG);
    const isItsOwn = text.startsWith("Error: ") && text.includes(root);
    if (host) tell(LOOKS.includes(what) ? "looks" : "needs", host);
    else if (error) say("broke", error, "breaks");
    else if (isItsOwn) say("wrote", text, "writes down an error");
  });
}

/** Whether a page only passes on how one of these calls failed: that is the call once more. */
export function passesOn(what: string, failures: string[]): boolean {
  const error = what.replace(/^[^:]*: (?:function threw: (?:\w*Error: )?)?/, "");
  return error !== "" && failures.some((failure) => failure.includes(`: ${error}`));
}

/** What the page at `root` calls `url` for, by its name: `list-notes`. */
export const calledAt = (url: string, root: string): string | undefined =>
  callAt(new URL(url).pathname, new URL(root).pathname)?.name;

/** Said of a page that has waited in vain for the answers from `open`. */
export function stillWaiting(open: string[] = [], root: string, limitMs: number): string[] {
  const names = listed([...new Set(open.map((url) => calledAt(url, root) ?? url))]);
  return names ? [`still waiting for ${names}: no answer after ${limitMs / 1000} s`] : [];
}

export const STANDS_STILL = "the page stands still, and answers nothing any more";

/** What has not ended by then never will: `undefined`. */
export async function orGiveUp<T>(work: Promise<T>, limitMs = 30_000) {
  const late = new Promise<undefined>((end) => setTimeout(end, limitMs, undefined).unref());
  return Promise.race([work.then((is) => ({ is })), late]);
}
