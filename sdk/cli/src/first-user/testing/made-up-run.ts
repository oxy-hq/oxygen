/** Runs that nobody made, for the tests of what is said about one. */

import { DESK, type Viewport } from "../../local-app/pages.js";
import type { OnScreen } from "../in-page.js";
import type { SaidPoint } from "../prompts.js";
import type { Run } from "../run.js";
import { account } from "./with-claude.js";

/** A text on the screen, as wide as its letters. */
export const text = (words: string, x: number, y: number): OnScreen => ({
  text: words,
  x,
  y,
  width: words.length * 8,
  height: 16
});

/** Run `number`, of four steps, with the same `texts` on every screen. */
export const madeUpRun = (
  number: number,
  points: SaidPoint[],
  { viewport = DESK, texts = [] }: { viewport?: Viewport; texts?: OnScreen[] } = {}
): Run => ({
  number,
  viewport,
  steps: [1, 2, 3, 4].map((n) => ({
    n,
    at: n * 30,
    place: [n * 10, 50],
    why: `reason ${n}`,
    look: { png: Buffer.from(`png ${n}`), webp: Buffer.from(`webp ${n}`), texts }
  })),
  account: account(points),
  faults: [],
  gaps: [],
  model: "fake",
  seconds: 60,
  usd: 0.5
});
