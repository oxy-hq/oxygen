/**
 * What only one version has at a place may be somewhere else in the other: in
 * other boxes, in fewer or more pieces, behind a tab, on another screen. That
 * is not new and not gone.
 */

import type { Finding } from "./look.js";
import { hasWords, plain, readingOf } from "./reading.js";
import type { Both } from "./shapes.js";
import { isSeen, type Spot } from "./spot.js";
import type { Viewer } from "./viewer.js";

/** Which version has it, when the other does not. */
export const sideOf = ({ before, after }: Pick<Finding, "before" | "after">): 0 | 1 | undefined =>
  after === "" ? 0 : before === "" ? 1 : undefined;

/** A text of the old version and one of the new, which are not one text whose number moved. */
export const asTwo = <T extends Finding>(one: T): T[] =>
  ([0, 1] as const).map((side) => ({
    ...one,
    kind: "words",
    way: undefined,
    by: 0,
    before: side === 0 ? one.before : "",
    after: side === 1 ? one.after : "",
    spots: side === 0 ? [one.spots[0], undefined] : [undefined, one.spots[1]]
  }));

/** Whether it is the count of something with its name, as `17 items`, and not a number in a row. */
export const isNamedCount = ({ kind, inRow, before, after }: Finding): boolean =>
  kind === "number" && !inRow && hasWords(before) && hasWords(after);

/** Where the other version has what one version has at a place. */
export type Where = "nowhere" | "at another place" | "in fewer places now" | "in more places now";

/** What a page says, in one of the views of a screen. */
interface Look {
  screen: string;
  view: string;
  /** The view that it was opened from; a screen is opened from none. */
  from: string | undefined;
  /** As one text, and each by itself. */
  all: string;
  each: string[];
}

type Told = Pick<Finding, "kind" | "what" | "where" | "before" | "after" | "isEmptied">;
type Count = (look: Look) => number;

/** How often `text` is said, also as a part of something longer. */
const times =
  (text: string): Count =>
  ({ all }) =>
    all.split(text).length - 1;

/** A number without words, as the digits of a card. */
const isLone = ({ before, after }: Told): boolean =>
  !hasWords(before || after) && readingOf(before || after).values.some(({ date }) => !date);

/** How often a look says what was found; `undefined` when it is not there whatever else says the same. */
function countOf(one: Told): Count | undefined {
  const { kind, before, after, isEmptied } = one;
  const name = plain(before || after);
  // A cell that is empty now is, and a dash in it says so, too.
  if (kind === "number" || isEmptied || name === "") return undefined;
  // A column is new although the word was on the page before, and not gone as long as it is.
  const text = kind === "column" && before === "" ? `|${name}` : name;
  // One word is the name of a column or a row when it stands alone: `Margin` is not `Margin %`, nor `12` `Dec 12`.
  const isPart = (kind === "words" && !isLone(one)) || / {2}/.test(text);
  return isPart ? times(text) : ({ each }) => each.filter((said) => said === text).length;
}

/** A viewer whose readings are kept. */
export interface Heard extends Viewer {
  /** Which view it shows, until it is opened anew. */
  shows(view: string): void;
}

/** All that both versions say at a desk, or on a phone. */
export function sayings() {
  const looks: Both<Look[]> = [[], []];
  /** The most that `count` finds in one reading. A page may be read before all of it is drawn. */
  const most = (side: number, isMeant: (look: Look) => boolean, count: Count): number =>
    Math.max(0, ...(looks[side] ?? []).filter(isMeant).map(count));
  const isAt = (screen: string, view: string) => (look: Look) =>
    look.screen === screen && look.view === view;
  const isSaidOn = (side: number, screen: string, text: string): boolean =>
    most(side, (look) => look.screen === screen, times(text)) > 0;

  return {
    /** Both viewers, with all they read from now on taken in here. */
    hearing: (viewers: Both<Viewer>): Both<Heard> => {
      const [old, now] = viewers.map((viewer, side): Heard => {
        let [screen, view] = ["", ""];
        let from: string | undefined;
        return {
          ...viewer,
          open: async (path) => {
            [screen, view, from] = [path, "", undefined];
            await viewer.open(path);
          },
          shows: (name) => {
            [from, view] = [view, name];
          },
          read: async () => {
            const spots = await viewer.read();
            const headings = new Set(spots.map(({ col }) => `|${plain(col)}`));
            const each = [...spots.filter(isSeen).map(textOf), ...headings];
            const all = each.join("");
            const isKnown = (look: Look) => isAt(screen, view)(look) && look.all === all;
            if (!looks[side]?.some(isKnown)) looks[side]?.push({ screen, view, from, all, each });
            return spots;
          }
        };
      });
      return [old as Heard, now as Heard];
    },
    /** Where the other version has what was found in this view of a screen. */
    whereIs: (one: Told, screen: string, view: string): Where => {
      const [side, said] = [sideOf(one), countOf(one)];
      if (side === undefined || !said) return "nowhere";
      const isHere = isAt(screen, view);
      const [mine, theirs] = [most(side, isHere, said), most(1 - side, isHere, said)];
      const first = looks[side]?.filter(isAt("", "")) ?? [];
      // At the address of a screen that it does not have, an app often shows its first one.
      const isOwn = (look: Look) =>
        look.screen === "" || !first.some(({ all }) => all === look.all);
      const isNewIn = (look: Look): boolean => {
        // Any number may be there by chance, but not with the same words beside it.
        if (isLone(one) && times(plain(one.where || one.what))(look) === 0) return false;
        const old = looks[side]?.filter(isAt(look.screen, look.view)).filter(isOwn) ?? [];
        if (old.length > 0) return said(look) > 0 && old.every((one) => said(one) === 0);
        // Only this version has that view. A menu that is open shows the page below it, too.
        const isBelow = isAt(look.screen, look.from ?? "");
        return said(look) > (look.from === undefined ? 0 : most(1 - side, isBelow, said));
      };
      // Of two rows with one name one may be gone.
      const isThere = theirs > 0 && theirs >= mine;
      if (isThere || looks[1 - side]?.some(isNewIn)) return "at another place";
      if (one.kind !== "words" || theirs === 0 || isLone(one)) return "nowhere";
      return side === 0 ? "in fewer places now" : "in more places now";
    },
    /** Whether a text stands in both versions in one and the same view of a page. */
    isInOneView: (text: string, screen: string): boolean => {
      const [page] = screen.split("?");
      const exact: Count = ({ each }) => (each.includes(plain(text)) ? 1 : 0);
      const isOwn = (look: Look) => look.screen.split("?")[0] === page && exact(look) > 0;
      return looks[0].some(
        (look) => isOwn(look) && most(1, isAt(look.screen, look.view), exact) > 0
      );
    },
    /**
     * Whether both versions have a screen that only `version` links to, by what they show at its
     * address. One that has none shows its first screen there, or says that there is none.
     * `undefined` when it is no screen of its own: the first one says all that it does.
     */
    isInBoth: (
      screen: string,
      read: Both<readonly Spot[]>,
      version: 0 | 1
    ): boolean | undefined => {
      const own = read.map((spots, side) =>
        spots
          .filter(isSeen)
          .map(textOf)
          .filter((text) => text !== "" && !isSaidOn(side, "", text))
      );
      if (own[version]?.length === 0) return undefined;
      return own.some((texts, side) => {
        const shared = texts.filter((text) => isSaidOn(1 - side, screen, text));
        return shared.length > texts.length / 2;
      });
    }
  };
}

const textOf = ({ text }: Spot): string => plain(text);
