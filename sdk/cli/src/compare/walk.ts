/**
 * Both versions of an app, walked through side by side: every screen, then
 * every view of it that a switch shows, and each screen on a phone.
 *
 * The two go in step, so what one shows is always compared with the same thing
 * in the other, and a picture is taken while the page still shows it.
 */

import type { LocalApp } from "../local-app/app.js";
import { compareLooks, type Finding } from "./look.js";
import { asTwo, type Heard, isNamedCount, sayings, sideOf, type Where } from "./moved.js";
import { noneYet } from "./names.js";
import { readingOf } from "./reading.js";
import { type LeftOut, type Screen, screenList } from "./screens.js";
import type { Both, Picture } from "./shapes.js";
import type { Spot } from "./spot.js";
import { ownViews, type SwitchView, sharedViews, switchFor, viewsInside } from "./switches.js";
import { both, type Viewer } from "./viewer.js";

/** One look at a screen in both versions, where something is not the same. */
export interface View {
  /** The switch that shows it; empty for the screen as it opens. */
  label: string;
  /** All that differs in it, for the marks on its pictures. */
  marks: Finding[];
  pictures: Both<Picture>;
}

/** Something of a screen, with the view it was first seen in. */
export interface Found extends Finding {
  view: string;
}

export interface ScreenWalk {
  path: string;
  label: string;
  /** Every number that was compared, and all that differs, each once. */
  found: Found[];
  views: View[];
  /** The names of all views that were looked at. */
  seen: string[];
  /** The views nobody looked at, and the parts that stayed shut, as those behind the rows of lists. */
  unseen: number;
  /** Of those, the ones that each version has for itself: what the other shows may be there. */
  behind: Both<number>;
  folded: number;
  /** Whether it opens with several groups of switches: nobody looked at what two of them show together. */
  isMixed: boolean;
  /** What else differs, and is at the same place on an earlier screen, as a menu is. */
  around: Finding[];
  /** How much of what one version has here the other has as well, at another place or not as often. */
  aside: number;
  /** What the app's own code stopped at in each version. */
  stops: Both<string[]>;
  /** Whether each version was still changing after all the time it was given. */
  restless: Both<boolean>;
}

/** A screen that only one of the versions has: there is nothing to hold it against. */
export interface AloneScreen {
  label: string;
  version: 0 | 1;
  picture: Picture;
  /** What the app's own code stopped at on it. */
  stops: string[];
}

export interface Walk {
  screens: ScreenWalk[];
  alone: AloneScreen[];
  /** What one version has at a place, and where the other has it. */
  moved: Map<string, Where>;
  leftOut: LeftOut[];
}

/** The view that every screen has on a small window. No switch is called so: `Phone` alone may be a way to order. */
export const PHONE_VIEW = "On a phone";
/** The most views of one screen that are looked at; half as many where a switch came up only with a view. */
const MOST_VIEWS = 40;
const isEnough = ({ seen }: ScreenWalk, { within }: SwitchView): boolean =>
  seen.length > (within ? MOST_VIEWS / 2 : MOST_VIEWS);
/** Of the views that only one version has, for what the other shows without them. */
const MOST_OWN = 12;
/** How often a screen is opened anew when no two looks at it agree. */
const LOOKS = 3;
/** What is left of a screen below the last thing that differs. */
const MARGIN = 160;

const differs = ({ kind, way }: Finding): boolean => kind !== "number" || way !== "same";

/** Only one version shows it, and a page is not drawn the same every time. */
const isDoubtful = ({ kind, before, after, way }: Finding): boolean =>
  kind !== "number" || before === "" || after === "" || way === "changed";

/**
 * What of a look was not found in the ones before it. In a row or on a card it
 * is known by what it is called there. What is in no list is known by that and
 * its place on the page as well, on whatever screen.
 */
function lookedAt() {
  const known = new Set<string>();
  const keysOf = (one: Finding, screen: string): string[] => {
    const { kind, what, where, before, after, inRow, spots } = one;
    const called = inRow || where !== "" ? [[screen, what, where]] : [];
    const placed = inRow ? [] : [[(spots[1] ?? spots[0])?.at, what, where]];
    return [...called, ...placed].map((by) => [kind, before, after, ...by].join("\0"));
  };
  return {
    newIn: (look: Finding[], screen: string): Finding[] =>
      look.filter((one) => !keysOf(one, screen).some((key) => known.has(key))),
    add: (look: Finding[], screen: string): void => {
      for (const one of look) for (const key of keysOf(one, screen)) known.add(key);
    }
  };
}

type Looks = ReturnType<typeof lookedAt>;
type Sayings = ReturnType<typeof sayings>;

const NOTHING_YET: Omit<ScreenWalk, "path" | "found" | "views" | "seen"> = {
  label: "",
  unseen: 0,
  behind: [0, 0],
  folded: 0,
  isMixed: false,
  around: [],
  aside: 0,
  stops: [[], []],
  restless: [false, false]
};

const saying = (look: Finding[]): string =>
  look.map(({ before, after }) => `${before}\0${after}`).join("\n");

/**
 * Compare what is on both pages. What only one version shows has to be there
 * again when the page is opened anew.
 */
async function sureLook(
  viewers: Both<Viewer>,
  isNew: (look: Finding[]) => Finding[],
  again: () => Promise<unknown>,
  telling = noneYet()
): Promise<Finding[]> {
  const read = async () =>
    compareLooks(...(await both(viewers, (viewer) => viewer.read())), telling);
  let look = await read();
  for (let looks = 1; looks < LOOKS && isNew(look).some(isDoubtful); looks += 1) {
    await again();
    const next = await read();
    const agrees = saying(next) === saying(look);
    look = next;
    if (agrees) break;
  }
  return look;
}

/** Pictures of both versions, as far down as something differs. */
async function pictured(viewers: Both<Viewer>, label: string, look: Finding[]): Promise<View> {
  const marks = look.filter(differs);
  const ends = marks.flatMap(({ spots }) => spots).map((spot) => (spot ? spot.y + spot.height : 0));
  const pictures = await both(viewers, (viewer) => viewer.picture(Math.max(0, ...ends) + MARGIN));
  return { label, marks, pictures };
}

/** Show one view of a version. `false` when that could not be done. */
async function show(viewer: Heard, view: SwitchView, version: 0 | 1): Promise<boolean> {
  const found = switchFor(await viewer.switches(), view, version);
  const isShown = found !== undefined && (found.on || (await viewer.press(found.id)));
  if (isShown) viewer.shows(view.label);
  return isShown;
}

async function switchTo(viewers: Both<Heard>, view: SwitchView): Promise<boolean> {
  if (view.within) await switchTo(viewers, view.within);
  const shown = await both(viewers, (viewer, at) => show(viewer, view, at));
  return shown[0] && shown[1];
}

/**
 * Read the views that one version has for itself, as long as the other shows
 * something that it `lacks`: that may be there now. How many were read, and how
 * many are left.
 */
async function lookBehind(
  viewers: Both<Heard>,
  lacks: (at: 0 | 1) => boolean
): Promise<Both<{ read: number; left: number }>> {
  const all = await both(viewers, (viewer) => viewer.switches());
  return both(viewers, async (viewer, at) => {
    const views = ownViews(all[at], all[at === 0 ? 1 : 0]);
    let read = 0;
    for (const view of views.slice(0, MOST_OWN)) {
      if (!lacks(at) || viewer.isRestless()) break;
      if (!(await show(viewer, view, at))) continue;
      await viewer.read();
      read += 1;
    }
    return { read, left: lacks(at) ? views.length - read : 0 };
  });
}

/** One screen at a desk, which both show already: as it opens, and then each view that its switches show. */
async function deskWalk(
  viewers: Both<Heard>,
  path: string,
  looks: Looks,
  said: Sayings
): Promise<ScreenWalk> {
  const screen: ScreenWalk = { ...NOTHING_YET, path, found: [], views: [], seen: [] };
  const open = () => both(viewers, (viewer) => viewer.open(path));
  const telling = noneYet();
  const lookAt = async (view: string, again: () => Promise<unknown>): Promise<void> => {
    const look = await sureLook(viewers, (all) => looks.newIn(all, path), again, telling);
    const fresh = looks.newIn(look, path);
    if (view === "") screen.around = look.filter((one) => differs(one) && !fresh.includes(one));
    looks.add(look, path);
    screen.seen.push(view);
    screen.found.push(...fresh.map((one) => ({ ...one, view })));
    if (!fresh.some(differs)) return;
    screen.views.push(await pictured(viewers, view, look));
    const lacks = (at: 0 | 1) =>
      fresh.some((one) => sideOf(one) === 1 - at && said.whereIs(one, path, view) === "nowhere");
    const [old, now] = await lookBehind(viewers, lacks);
    screen.behind = [screen.behind[0] + old.left, screen.behind[1] + now.left];
    if (old.read + now.read > 0) await again();
  };
  await lookAt("", open);
  screen.folded = Math.max(...(await both(viewers, (viewer) => viewer.folded())));
  const switches = () => both(viewers, (viewer) => viewer.switches());
  const atFirst = await switches();
  const groups = sharedViews(atFirst);
  screen.isMixed = groups.length > 1;
  // More are added meanwhile: what comes up with a view is looked at after all that was there.
  for (const group of groups) {
    for (const view of group.filter(({ isFirst }) => !isFirst)) {
      const anew = async () => {
        await open();
        return switchTo(viewers, view);
      };
      // One that never comes to rest would be waited for after every press.
      const isTooMuch = isEnough(screen, view) || viewers.some((x) => x.isRestless());
      if (isTooMuch || !((await switchTo(viewers, view)) || (await anew()))) screen.unseen += 1;
      else {
        await lookAt(view.label, anew);
        groups.push(...viewsInside(view, await switches(), atFirst[1]));
      }
    }
    if (group === groups.at(-1)) break;
    // The next one is looked at with these as they were.
    const first = group.find(({ isFirst }) => isFirst);
    if (!first || !(await switchTo(viewers, first))) await open();
  }
  return screen;
}

/** How each number in a text that is not what it was moved: a phone may write five of them on one line. */
function movesIn({ before, after }: Finding): string[] {
  const [old, now] = [readingOf(before), readingOf(after)];
  if (old.shape !== now.shape) return [`${before}\0${after}`];
  const moves = old.values.map(({ size }, at) => `${size}\0${now.values[at]?.size}`);
  return moves.filter((_, at) => old.values[at]?.size !== now.values[at]?.size);
}

/** What only a phone shows of a screen, and its pictures there when anything differs. */
async function addPhone(
  screen: ScreenWalk,
  viewers: Both<Viewer>,
  { look, looks, moves }: { look: Finding[]; looks: Looks; moves: Set<string> }
): Promise<void> {
  for (const one of screen.found.filter(differs)) for (const move of movesIn(one)) moves.add(move);
  const fresh = looks
    .newIn(look, screen.path)
    .filter((one) => differs(one) && movesIn(one).some((move) => !moves.has(move)));
  looks.add(look, screen.path);
  screen.found.push(...fresh.map((one) => ({ ...one, view: PHONE_VIEW })));
  const isAny = fresh.length > 0 || (screen.views.length > 0 && look.some(differs));
  if (isAny) screen.views.push(await pictured(viewers, PHONE_VIEW, look));
}

interface Viewers {
  desk: Both<Viewer>;
  phone: Both<Viewer>;
}

/** What was wrong with the pages themselves since this was last asked. */
function troubleOn({ desk, phone }: Viewers): Pick<ScreenWalk, "stops" | "restless"> {
  const stopsOf = (at: 0 | 1) => [...new Set([...desk[at].stops(), ...phone[at].stops()])];
  const isRestless = (at: 0 | 1) => desk[at].isRestless() || phone[at].isRestless();
  return { stops: [stopsOf(0), stopsOf(1)], restless: [isRestless(0), isRestless(1)] };
}

/** All that a page says in both versions, and where: the same page at another address has the same. */
const allOn = (read: Both<readonly Spot[]>): string =>
  read.map((spots) => spots.map(({ at, text }) => `${at} ${text}`).join("\n")).join("\0");

/** The screens without what the other version has, too, and where it has those texts. */
function withoutMoved(
  screens: ScreenWalk[],
  said: Record<"desk" | "phone", Sayings>
): Pick<Walk, "screens" | "moved"> {
  const moved = new Map<string, Where>();
  const isLeft = (one: Finding, path: string, view: string): boolean => {
    const text = one.before || one.after;
    const isOnPhone = view === PHONE_VIEW;
    // What a desk shows is not there on a phone. But what a tab hides there is behind it on both, and no phone is asked for its tabs.
    const where = isOnPhone
      ? (moved.get(text) ?? said.phone.whereIs(one, path, ""))
      : said.desk.whereIs(one, path, view);
    if (where !== "nowhere") moved.set(text, where);
    return where === "nowhere";
  };
  // What a page still says of a list in another view is not the count of a new one here.
  const apart =
    (path: string, view?: string) =>
    <T extends Finding & { view?: string }>(one: T): T[] => {
      const { isInOneView } = (view ?? one.view) === PHONE_VIEW ? said.phone : said.desk;
      return isNamedCount(one) && differs(one) && isInOneView(one.before, path)
        ? asTwo(one)
        : [one];
    };
  const left = screens.map((screen) => {
    const { path, around, views } = screen;
    const all = screen.found.flatMap(apart(path));
    const found = all.filter((one) => isLeft(one, path, one.view));
    return {
      ...screen,
      found,
      aside: all.length - found.length,
      around: around.filter(({ before, after }) => !moved.has(before || after)),
      views: views
        .map((view) => ({
          ...view,
          marks: view.marks
            .flatMap(apart(path, view.label))
            .filter((one) => isLeft(one, path, view.label))
        }))
        .filter(({ marks }) => marks.length > 0)
    };
  });
  // What is said as new or gone on a screen is not said as moved, too.
  for (const one of left.flatMap(({ found }) => found)) moved.delete(one.before || one.after);
  return { screens: left, moved };
}

/** What both show at the address of a screen, and whether both have it: `undefined` when it is but a view of the first one. */
async function openAt(desk: Both<Heard>, { path, isIn }: Screen, said: Sayings) {
  await both(desk, (viewer) => viewer.open(path));
  const read = await both(desk, (viewer) => viewer.read());
  const links = await both(desk, (viewer) => viewer.links());
  const version = isIn[0] ? 0 : 1;
  const isInBoth = (isIn[0] && isIn[1]) || said.isInBoth(path, read, version);
  // One without it shows another screen there, and the links of that one are known.
  const own = [version === 0 ? links[0] : [], version === 1 ? links[1] : []] as const;
  return { read, links: isInBoth ? links : own, version, isInBoth } as const;
}

/** The screen that both show, which one of them says it has. What the other stops at there says nothing. */
async function onlyOn(desk: Both<Viewer>, version: 0 | 1, label: string): Promise<AloneScreen> {
  const picture = await desk[version].picture(Number.POSITIVE_INFINITY);
  const stops = desk.map((viewer) => viewer.stops());
  return { label, version, picture, stops: stops[version] ?? [] };
}

/** Look at every screen of an app in both versions. `onScreen` hears of each before it is opened. */
export async function walkBoth(
  viewers: Viewers,
  app: Pick<LocalApp, "basePath" | "name">,
  onScreen: (label: string) => void = () => undefined
): Promise<Walk> {
  // Each is a page of its own: what a phone still says may be gone at a desk.
  const said = { desk: sayings(), phone: sayings() };
  const [desk, phone] = [said.desk.hearing(viewers.desk), said.phone.hearing(viewers.phone)];
  const list = screenList(app.basePath, app.name);
  const [looks, onPhones] = [lookedAt(), lookedAt()];
  const moves = new Set<string>();
  /** Each page by what it says, with the address it was first seen at. */
  const pages = new Map<string, string>();
  const screens: ScreenWalk[] = [];
  const alone: AloneScreen[] = [];
  for (let screen = list.next(); screen; screen = list.next()) {
    const { path } = screen;
    onScreen(list.labelOf(path));
    const { read, links, version, isInBoth } = await openAt(desk, screen, said.desk);
    list.add(links);
    if (isInBoth === false) alone.push(await onlyOn(desk, version, list.labelOf(path)));
    if (!isInBoth) continue;
    const page = allOn(read);
    if (pages.has(page)) {
      // An app gets to its first screen by another address, and that one has a name.
      if (pages.get(page) === "") list.isRootAt(path);
      // What it stops at was said with the other one.
      troubleOn({ desk, phone });
      continue;
    }
    pages.set(page, path);
    const phoneLook = async () => {
      const open = () => both(phone, (viewer) => viewer.open(path));
      await open();
      return sureLook(phone, (look) => onPhones.newIn(look, path), open);
    };
    const [walked, look] = await Promise.all([deskWalk(desk, path, looks, said.desk), phoneLook()]);
    onPhones.add(look, path);
    await addPhone(walked, phone, { look, looks, moves });
    screens.push({ ...walked, ...troubleOn({ desk, phone }) });
  }
  const named = screens.map((screen) => ({ ...screen, label: list.labelOf(screen.path) }));
  return { ...withoutMoved(named, said), alone, leftOut: list.leftOut() };
}
