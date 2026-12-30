/**
 * The part of a screen that shows a point: large enough to read, small enough
 * to see at once what it is about.
 */

import type { Viewport } from "../local-app/pages.js";
import type { Box } from "./in-page.js";
import { around } from "./marks.js";
import type { Point } from "./points.js";
import type { Place } from "./second-look.js";

export interface Crop {
  /** What it shows, all of one screen. */
  places: [Place, ...Place[]];
  /** The part of the screen, in its own pixels. */
  view: Box;
}

/** Room between a mark and the edge. */
const ROOM = 28;
/** The largest part whose words can still be read in a card. */
const WIDEST = 700;
const TALLEST = 500;
/** The narrowest that still shows what stands around a mark. */
const NARROWEST = 520;

const withRoom = ({ width, height }: Box) => [width + 2 * ROOM, height + 2 * ROOM] as const;

/** What a number is about stands before it and above it, so the part ends soon after the mark. */
function viewOf(marked: Box, screen: Viewport): Box {
  const [wide, tall] = withRoom(marked);
  const width = Math.min(Math.max(wide, NARROWEST), screen.width);
  const height = Math.min(Math.max(tall, width / 2), screen.height);
  const startOf = (end: number, size: number, most: number) =>
    Math.min(Math.max(end + ROOM - size, 0), most - size);
  return {
    x: startOf(marked.x + marked.width, width, screen.width),
    y: startOf(marked.y + marked.height, height, screen.height),
    width,
    height
  };
}

const cropOf = (places: Crop["places"]): Crop => ({
  places,
  view: viewOf(around(places.map(({ mark }) => mark)), places[0].run.viewport)
});

/**
 * One part when both places fit in it, or else one for each, above each other:
 * that is how a person sees that they do not agree.
 */
export function cropsOf({ shown: [first, second] }: Point): Crop[] {
  if (!first) return [];
  if (!second) return [cropOf([first])];
  const [wide, tall] = withRoom(around([first.mark, second.mark]));
  const isOne = first.step === second.step && wide <= WIDEST && tall <= TALLEST;
  return isOne ? [cropOf([first, second])] : [cropOf([first]), cropOf([second])];
}
