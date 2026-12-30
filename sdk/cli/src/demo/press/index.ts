/** `oxyc demo --press`: everything in an app pressed on made-up data, and what came of it. */

import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { withBrowser } from "../../local-app/pages.js";
import type { Demo } from "../open.js";
import { type Found, lookAgain } from "./again.js";
import { Hand } from "./hand.js";
import { refusedByPublish } from "./say.js";
import { GAVE_UP, Walk } from "./walk.js";

export type Pressed = Awaited<ReturnType<typeof pressAll>>;

const UNASKED = "a function that the pages name, and nothing asked for";
const UNOPENED = "a screen that was not opened, as there are more than it opens";

/** What was not even reached: such functions, and such screens. */
function untouched({ screens, hand }: Walk): Found[] {
  const { app, sample } = hand.demo;
  const files = readdirSync(app.built, { recursive: true, encoding: "utf8" });
  const scripts = files.filter((file) => file.endsWith(".js"));
  const pages = scripts.map((file) => readFileSync(join(app.built, file), "utf8")).join("\n");
  const isNamed = (name: string) => new RegExp(`["'\`]${name}["'\`]`).test(pages);
  const unasked = sample.own.functions.filter((name) => !hand.asked.has(name) && isNamed(name));
  const left = (why: string) => (place: string) => ({ place, way: [], why });
  return [
    ...unasked.map(left(UNASKED)),
    ...Array.from(screens.left, (path) => left(UNOPENED)(`/${path}`))
  ];
}

/** Press everything in the app that `open` opens. Pictures of what does not work go to `folder`. */
export async function pressAll(open: () => Promise<Demo>, folder: string) {
  const began = Date.now();
  const asked = new Set<string>();
  /** Do `work` in an app that was just opened. */
  const inside = async <T>(work: (hand: Hand) => Promise<T>): Promise<T> => {
    const demo = await open();
    const all = withBrowser(demo.app, (browser) => work(new Hand(browser, demo, asked)));
    return all.finally(() => demo.close());
  };
  const walk = await inside((hand) => new Walk(hand).all());
  const found = await inside((hand) => lookAgain(hand, [...walk.seen.values()], folder));
  const isFault = ({ why, isDoubt }: Found) => !why && !isDoubt;
  const faults = [...refusedByPublish(walk.hand.demo.app), ...found.filter(isFault)];
  const screens = walk.screens.paths.length;
  const gaveUp = walk.left.filter(({ why }) => why?.startsWith(GAVE_UP)).length;
  return {
    presses: walk.presses,
    screens,
    seconds: Math.round((Date.now() - began) / 1000),
    /** Whether that nothing is broken says anything: it does not when nothing could be pressed. */
    isKnown: walk.presses > 0 && gaveUp < screens,
    faults,
    /** What a person has to look at: it may be meant so. */
    doubts: found.filter(({ isDoubt }) => isDoubt),
    /** What could not be made up. */
    gaps: walk.hand.demo.sample.gaps(),
    /** What is no fault of the app, and what was left out. */
    notes: [...found.filter(({ why }) => why), ...walk.left, ...untouched(walk), ...walk.alike]
  };
}
