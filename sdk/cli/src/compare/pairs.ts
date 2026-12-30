/**
 * Which text of one version is which text of the other.
 *
 * Two are one thing when they are called the same, or when they say the same at
 * the same place. A list is often sorted by the very number that moved, so where
 * something stands says little; and where nothing speaks for two texts being one,
 * the old one is gone and the new one is new, which is then still true.
 */

import { A_CHART, counted, isChart, NAMED, placeOf, push, type Text } from "./names.js";
import { areAlike, hasWords, isEmpty, plain, readingOf } from "./reading.js";
import { isAmount } from "./spot.js";

/** What it goes by; `undefined` for one that has no such thing. */
type KeyOf<T> = (one: T) => string | undefined;

/** Two lists, and what of them has been found to be the same so far. */
function pairing<T>(before: T[], after: T[]) {
  const twins = new Map<T, T>();
  const taken = new Set<T>();
  const byKey = (all: T[], keyOf: KeyOf<T>): Map<string, T[]> => {
    const left = new Map<string, T[]>();
    for (const one of all) {
      const key = twins.has(one) || taken.has(one) ? undefined : keyOf(one);
      if (key !== undefined) push(left, key, one);
    }
    return left;
  };
  const pair = (
    keyOf: KeyOf<T>,
    then: KeyOf<T>,
    isSure: (mine: number, theirs: number) => boolean
  ): void => {
    const there = byKey(after, then);
    for (const [key, mine] of byKey(before, keyOf)) {
      const theirs = there.get(key) ?? [];
      if (!isSure(mine.length, theirs.length)) continue;
      for (const [at, one] of mine.slice(0, theirs.length).entries()) {
        twins.set(one, theirs[at] as T);
        taken.add(theirs[at] as T);
      }
    }
  };
  return {
    twins,
    /** What says the same is the same, however many there are. */
    bySaying: (keyOf: KeyOf<T>, then = keyOf) => pair(keyOf, then, () => true),
    /** The first is the first, the second the second. Of three now four, nobody knows which one came. */
    byName: (keyOf: KeyOf<T>, then = keyOf) => pair(keyOf, then, (mine, theirs) => mine === theirs),
    /** The only one of a key is the only one of it. */
    byOnly: (keyOf: KeyOf<T>, then = keyOf) =>
      pair(keyOf, then, (mine, theirs) => mine + theirs === 2),
    gone: () => before.filter((one) => !twins.has(one)),
    came: () => after.filter((one) => !taken.has(one))
  };
}

export type Row = Text[];

const digitsOf = (text: string): string => text.replace(/[^\d.,]/g, "");

/** All its words, in however many texts they are written. */
const saying = (row: Row): string => row.map(({ text }) => plain(text) || text).join("");

/** For each column that names the rows, the words that are a row's own. A mark like `Late`, in one row today, names none. */
function namesOfRows(rows: Row[]): Array<Map<Row, string[]>> {
  const columns = new Map<string, Array<readonly [row: Row, text: string]>>();
  for (const row of rows) {
    for (const one of row) push(columns, one.col || placeOf(one), [row, one.text] as const);
  }
  return [...columns.values()].flatMap((cells) => {
    const times = counted(cells.map(([, text]) => plain(text)));
    const names = new Map<Row, string[]>();
    for (const [row, text] of cells) {
      const isName = hasWords(text) && !isAmount(text) && times.get(plain(text)) === 1;
      if (isName) push(names, row, plain(text));
    }
    return names.size >= new Set(cells.map(([row]) => row)).size * NAMED ? [names] : [];
  });
}

/** Which row is which: by all it says, by what a column of names calls it, or as the page's reader named it. */
export function pairRows(before: Row[], after: Row[]) {
  const rows = pairing(before, after);
  rows.bySaying(saying);
  const [old, now] = [namesOfRows(before), namesOfRows(after)];
  // A column may have another heading now, and is known by the names in it.
  const columns = old.flatMap((mine) =>
    now.flatMap((theirs) => {
      const there = new Set([...theirs.values()].flat());
      const shared = new Set([...mine.values()].flat().filter((name) => there.has(name)));
      return shared.size > 0 ? [{ sides: [mine, theirs] as const, shared }] : [];
    })
  );
  const nameIn = (side: 0 | 1) => (row: Row) => {
    const column = columns.find(({ sides }) => sides[side].has(row));
    const names = column?.sides[side].get(row) ?? [];
    return names.find((name) => column?.shared.has(name)) ?? names[0];
  };
  rows.byName(nameIn(0), nameIn(1));
  // Two rows that have names of their own, and not the same, are two things.
  const isNamed = (row: Row) => [...old, ...now].some((names) => names.has(row));
  rows.byName((row) => (isNamed(row) ? undefined : (row[0]?.row ?? undefined)));
  return rows;
}

export interface Paired {
  pairs: Array<readonly [before: Text, after: Text]>;
  gone: Text[];
  came: Text[];
}

/**
 * The texts of two versions, those of a row only among those of the same row.
 * `rowNow` has the row of the new version for each of the old one, and `nowCalled` the
 * heading of each column that has another one now.
 */
export function pairTexts(
  before: Text[],
  after: Text[],
  rowNow: Map<string, string>,
  nowCalled: Map<string, string>
): Paired {
  const inBoth = (namesOf: (text: Text) => string[]) => {
    const [old, now] = [before, after].map((texts) => new Set(texts.flatMap(namesOf)));
    return (name: string): boolean =>
      name !== "" && old?.has(name) === true && now?.has(name) === true;
  };
  const isName = inBoth(({ what, within }) => [what, ...within]);
  const isSaid = inBoth(({ text }) => [text]);
  /** The words of each label, and what it says now. */
  const nowSaid = new Map<string, string>();
  /**
   * What a text outside the rows is called. A name that the other version says and
   * calls nothing by is left out; what has one that it never says is not there.
   */
  const namesOf = ({ what, within }: Text): Set<string> =>
    new Set(
      [what, ...within]
        .filter((name) => name !== "" && (isName(name) || !isSaid(name)))
        .map((name) => nowSaid.get(name) ?? name)
    );
  /** A key that holds only inside the same row; there is none for a row that one version has. */
  const inRow = (keyOf: KeyOf<Text>): [KeyOf<Text>, KeyOf<Text>] => {
    const inside = (rowOf: (row: string) => string | undefined) => (text: Text) => {
      const row = text.row === null ? "" : rowOf(text.row);
      const key = keyOf(text);
      return row === undefined || key === undefined ? undefined : `${row}\0${key}`;
    };
    return [inside((row) => rowNow.get(row)), inside((row) => row)];
  };
  /** The same under the heading or the names that a text has. */
  const named = (keyOf: KeyOf<Text>): [KeyOf<Text>, KeyOf<Text>] =>
    inRow((text) => {
      const { row, col } = text;
      const own = row === null ? namesOf(text) : [nowCalled.get(col) ?? col];
      const key = keyOf(text);
      return key && [...own, key].join("\0");
    });
  const texts = pairing(before, after);
  texts.byName(...named((text) => (isChart(text) ? A_CHART : readingOf(text.text).shape)));
  // Its name is another one now, or it changed places.
  texts.bySaying(...inRow(({ text }) => (hasWords(text) ? plain(text) : text)));
  // What stands where other words were, or a dash in the place of a number.
  texts.byName(
    ...named((text) => {
      if (text.row !== null && text.col !== "") return "the cell";
      return hasWords(text.text) || isEmpty(text.text) ? placeOf(text) : undefined;
    })
  );
  // The one number of its kind beside a label that has other words now.
  for (const [old, now] of texts.twins) {
    if (isName(old.text) || !areAlike(old.text, now.text)) continue;
    for (const { text } of [old, now]) nowSaid.set(text, now.text);
  }
  texts.byOnly(
    ...named(({ what, text }) => {
      const label = nowSaid.get(what);
      return label && `${label}\0${readingOf(text).shape}`;
    })
  );
  // The same digits beside the same label, in dollars before and in euros now.
  texts.byOnly(...named(({ what, text }) => (hasWords(text) ? undefined : what && digitsOf(text))));
  return { pairs: [...texts.twins], gone: texts.gone(), came: texts.came() };
}
