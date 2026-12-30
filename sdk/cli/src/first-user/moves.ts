/**
 * What a person can do with a screen: look, press, type, scroll and the like.
 * The AI has these moves and no others.
 *
 * Some of what a person sees is drawn by the machine and not by the page: the
 * open list of a field, or a calendar. No picture of the page shows those, so a
 * press that opens one says so in words. Without that the AI would report a
 * button that "does nothing".
 */

import type { Page, Viewport } from "../local-app/pages.js";
import { opensAt } from "./in-page.js";

/** What the AI gave with a move: the parts the move takes, and why. */
export type Given = Partial<
  Record<"x" | "y" | "pixels", number> &
    Record<"why" | "text" | "key" | "option" | "direction", string>
>;

export interface Move {
  /** What it does, in words for the AI. */
  what: string;
  /** Its parts, as JSON schema. All of them are needed. */
  takes: Partial<Record<keyof Given, object>>;
  /** Does it. A sentence it gives back is said to the AI beside the picture. */
  act(page: Page, given: Given, viewport: Viewport): Promise<unknown>;
}

const X = { type: "number", description: "pixels from the left edge of the picture" };
const Y = { type: "number", description: "pixels from the top edge of the picture" };
const DIRECTIONS = ["up", "down", "left", "right"];
const KEYS = ["Enter", "Escape", "Tab", "ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight"];

/** Explanations that open under the pointer wait a moment first. */
const POINTED_MS = 600;
/** A list or a calendar that takes longer than this is not going to take it. */
const PICKED = { timeout: 1_000 };
/** More choices than this are counted, not read out. */
const READ_OUT = 40;

export const placeOf = ({ x, y }: Given): [number, number] => [Number(x), Number(y)];

async function press(page: Page, given: Given, { mobile }: Viewport): Promise<string | undefined> {
  const place = placeOf(given);
  const opens = await page.evaluate(opensAt, place);
  if (opens === "a calendar") return "A calendar opens. Give the date with choose, as 2026-01-31.";
  if (opens) {
    const choices = opens.slice(0, READ_OUT).map((choice) => `"${choice}"`);
    return `A list of ${opens.length} opens: ${choices.join(", ")}. Pick one with choose.`;
  }
  if (mobile) await page.touchscreen.tap(...place);
  else await page.mouse.click(...place);
  return undefined;
}

async function choose(page: Page, { option = "" }: Given): Promise<string | undefined> {
  const list = page.locator("select:focus");
  const isList = (await list.count()) > 0;
  const picked = isList
    ? list.selectOption({ label: option.trim() }, PICKED)
    : page.locator("input:focus").fill(option.trim(), PICKED);
  const refused = `"${option}" cannot be picked. Press the field again to see what can.`;
  return picked.then(
    () => undefined,
    () => refused
  );
}

async function scroll(page: Page, given: Given): Promise<void> {
  const { direction = "", pixels } = given;
  const far = /up|left/.test(direction) ? -Number(pixels) : Number(pixels);
  await page.mouse.move(...placeOf(given));
  if (/left|right/.test(direction)) await page.mouse.wheel(far, 0);
  else await page.mouse.wheel(0, far);
}

/** Every tab begins on an empty page. Going back to it leaves the app, and nothing leads in again. */
async function back(page: Page): Promise<unknown> {
  const tab = await page.context().newCDPSession(page);
  const { currentIndex, entries } = await tab.send("Page.getNavigationHistory");
  await tab.detach();
  if ((entries[currentIndex - 1]?.url ?? "about:blank") !== "about:blank") return page.goBack();
  return "That would leave the app, which has no earlier page here. You stay where you are.";
}

export const MOVES: Record<string, Move> = {
  look: { what: "Look at the screen again.", takes: {}, act: async () => undefined },
  press: { what: "Press a place on the screen once.", takes: { x: X, y: Y }, act: press },
  point_at: {
    what: "Hold the pointer over a place without pressing, for example on a chart or an icon.",
    takes: { x: X, y: Y },
    act: async (page, given) => {
      // In steps, as a hand moves: some charts only follow a pointer that arrives.
      await page.mouse.move(...placeOf(given), { steps: 6 });
      await page.waitForTimeout(POINTED_MS);
    }
  },
  type: {
    what: "Type into the field you pressed last. It replaces what was in it.",
    takes: { text: { type: "string" } },
    act: async ({ keyboard }, { text = "" }) => {
      await keyboard.press("ControlOrMeta+A");
      await keyboard.press("Backspace");
      await keyboard.type(text, { delay: 10 });
    }
  },
  key: {
    what: "Press one key.",
    takes: { key: { type: "string", enum: KEYS } },
    act: ({ keyboard }, { key = "" }) => keyboard.press(key)
  },
  choose: {
    what: "Pick from a list or a calendar, after you were told that a press opened one.",
    takes: { option: { type: "string", description: "the words of the option, or a date" } },
    act: choose
  },
  scroll: {
    what: "Scroll what is under a place: the page, or a table or panel that scrolls by itself.",
    takes: {
      x: X,
      y: Y,
      direction: { type: "string", enum: DIRECTIONS },
      pixels: { type: "number", description: "how far; most of a screen is a good step" }
    },
    act: scroll
  },
  back: {
    what: "Go back, as the browser's own back button does.",
    takes: {},
    act: back
  }
};

/** The moves a screen has. On a phone nothing can be pointed at without a press. */
export const movesOn = ({ mobile }: Viewport): string[] =>
  Object.keys(MOVES).filter((name) => !mobile || name !== "point_at");
