/**
 * What `oxyc demo --press` needs of a page: what there is to press on it, where
 * a hand would press it, what a person might type into a field, and whether
 * anything came of it. Runs in the page, from before the app's own scripts.
 */

import type { Control, PressPage } from "../src/demo/press/parts.js";
import { CONTROL, FRAME, fieldsAround, handOf, lines, list, thing } from "./press/things.js";
import { valueFor } from "./press/values.js";

type At = [x: number, y: number];

/** The middle first, and then where a heading that stays or a button in a row is not in the way. */
const SPOTS = [0.5, 0.1, 0.9, 0.3, 0.7].flatMap((x) => [0.5, 0.2, 0.8].map((y): At => [x, y]));

/** What lies free in the window stays where it is. A map that was moved puts itself back at once. */
async function placeOf(id: number, isMoved = false): Promise<At | null> {
  const hand = handOf(thing(id));
  if (!hand) return null;
  if (isMoved) hand.scrollIntoView({ block: "center", inline: "nearest", behavior: "instant" });
  if (isMoved) await happened();
  const { left, top, width, height } = hand.getBoundingClientRect();
  const isFree = (at: At) => {
    const hit = document.elementFromPoint(...at);
    return hand.contains(hit) && (hit?.closest(CONTROL) ?? hand).contains(hand);
  };
  const free = SPOTS.map(([x, y]): At => [left + x * width, top + y * height]).find(isFree);
  return free ?? (isMoved ? null : placeOf(id, true));
}

/** How often anything happened that a person may notice. */
let times = 0;
const notice = () => void ++times;

const isAppsOwn = ({ target }: Event | MutationRecord): boolean =>
  !(target instanceof Element ? target : (target as Node).parentElement)?.closest(FRAME);
const ALL = { subtree: true, childList: true, attributes: true, characterData: true };
new MutationObserver((changes) => changes.some(isAppsOwn) && notice()).observe(document, ALL);
addEventListener("scroll", notice, true);
addEventListener("focusin", (at) => (at.target as Element).matches("input,textarea") && notice());

// The person's own clipboard and printer stay out of it.
window.print = notice;
const keep = async () => notice();
Object.assign(navigator.clipboard ?? {}, { writeText: keep, write: keep });

/** The browser's own, before the page's clock is taken over. It has told of all scrolling by then. */
const { requestAnimationFrame: atNextFrame } = window;

/** What is drawn on a canvas tells nobody that it has changed: it may have. */
const soFar = () => (document.querySelector("canvas") ? ++times : times);
const happened = () => new Promise<number>((done) => atNextFrame(() => done(soFar())));

/** The time of day moves by itself. */
const A_TIME = /\d{1,2}:\d{2}(?::\d{2})?/g;
/** A page without words is not empty when it shows a picture. */
const words = () =>
  lines(document.body).join("\n").replace(A_TIME, "") ||
  (document.querySelector("img,canvas,video,iframe,embed") ? "a picture" : "");

function fieldsOf(id: number): Control[] {
  // The list comes first: it looks at what is shown now.
  const [all, fields] = [list(), fieldsAround(thing(id) ?? document.body)];
  return all.filter((one) => fields.some((field) => field === thing(one.id)));
}

const page: PressPage = { list, words, placeOf, element: thing, valueFor, fieldsOf, happened };
Object.assign(window, { __oxyPress: page });
