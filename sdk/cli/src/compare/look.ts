/**
 * What is not the same on one look at a screen, in two versions of an app that
 * were given the same data.
 *
 * A text whose words agree and whose number does not is a number that moved.
 * What only one version says is told apart from that: a new word is not a new
 * number.
 */

import {
  A_CHART,
  isChart,
  namedTexts,
  noneYet,
  placeOf,
  push,
  type Telling,
  type Text
} from "./names.js";
import { pairRows, pairTexts, type Row } from "./pairs.js";
import { areAlike, type Change, changeOf, plain, type Way } from "./reading.js";
import { isSeen, type Spot } from "./spot.js";

export interface Finding {
  kind: "number" | "words" | "row" | "column";
  /** The heading of its column, or the words beside it. */
  what: string;
  /** The row or the card it is in. */
  where: string;
  /** Empty when only the new version has it. */
  before: string;
  /** Empty when only the old version has it. */
  after: string;
  /** Of a number: how it went, and how far. The same numbers are in here, too, to know of how many. */
  way?: Way;
  by: number;
  /** In a row of a list, and so under a name that holds in every view of it. */
  inRow: boolean;
  /** A cell that is empty in one version: both have its row and its column, and the row says it nowhere else. */
  isEmptied?: true;
  /** Where it is in each version; `undefined` where it is not there. */
  spots: readonly [before: Spot | undefined, after: Spot | undefined];
}

const ON_A_CHART = /^(.*?svg\d+)>/;

/** The box around some texts. */
export function boxAround(spots: readonly Spot[]): Pick<Spot, "x" | "y" | "width" | "height"> {
  const [x, y] = [Math.min(...spots.map((s) => s.x)), Math.min(...spots.map((s) => s.y))];
  const right = Math.max(...spots.map((s) => s.x + s.width));
  const bottom = Math.max(...spots.map((s) => s.y + s.height));
  return { x, y, width: right - x, height: bottom - y };
}

/**
 * The page with all that is written on a chart as one text. The marks along its
 * edges say how far it goes, and one that is drawn a little wider has others:
 * none of them is a number that can move.
 */
function chartsAsOne(page: readonly Spot[]): Spot[] {
  const charts = new Map<string, Spot[]>();
  const texts: Spot[] = [];
  for (const spot of page) {
    const chart = ON_A_CHART.exec(spot.at)?.[1];
    if (chart === undefined) texts.push(spot);
    else push(charts, chart, spot);
  }
  for (const [at, spots] of charts) {
    const text = spots.map((spot) => spot.text).join(" ");
    texts.push({ ...(spots[0] as Spot), ...boxAround(spots), at, text });
  }
  return texts;
}

/** The page with a letter that stands right behind a text, as the `s` of `PO` and `s`, in one text with it. */
function piecesAsOne(page: readonly Spot[]): Spot[] {
  const texts: Spot[] = [];
  for (const spot of page) {
    const last = texts.at(-1);
    const isNext =
      last !== undefined &&
      isSeen(spot) &&
      last.row === spot.row &&
      Math.abs(spot.x - last.x - last.width) < 1 &&
      Math.abs(spot.y - last.y) < last.height &&
      /\p{L}$/u.test(last.text) &&
      /^\p{Ll}+$/u.test(spot.text);
    if (isNext)
      texts.splice(-1, 1, { ...last, ...boxAround([last, spot]), text: last.text + spot.text });
    else texts.push(spot);
  }
  return texts;
}

interface Page {
  /** All but the headings of its tables. */
  texts: Text[];
  rows: Map<string, Row>;
  headings: Map<string, Text[]>;
}

/** The row over a table's columns says nothing but their headings. */
const isHeading = (row: Row): boolean =>
  row.every(({ col, text }) => col !== "" && col.includes(text));

function pageOf(spots: readonly Spot[], telling: Telling): Page {
  const all = new Map<string, Row>();
  const texts = namedTexts(piecesAsOne(chartsAsOne(spots)), telling);
  for (const text of texts) if (text.row !== null) push(all, text.row, text);
  const rows = new Map([...all].filter(([, row]) => !isHeading(row)));
  const headings = new Map<string, Text[]>();
  for (const row of all.values()) {
    if (isHeading(row)) for (const text of row) push(headings, text.col, text);
  }
  return { texts: texts.filter(({ row }) => row === null || rows.has(row)), rows, headings };
}

/** What a row is made of: the headings over it, or where in it each text stands. */
const makeOf = (text: Text): string => text.col || placeOf(text).replace(/\d+/g, "");

/**
 * A row more or fewer is one of a list that both versions have: `others` of it are
 * in both, or its headings are. Of a list that is new or gone each text is said.
 */
function ofLists(rows: Row[], others: Iterable<Row>, { headings }: Page): Row[] {
  const makes = new Set([...headings.keys(), ...[...others].flat().map(makeOf)]);
  return rows.filter((row) => {
    const shared = row.filter((text) => makes.has(makeOf(text))).length;
    return (row.length > 1 || row[0]?.col !== "") && shared * 2 > row.length;
  });
}

/** Two headings are one column with another name when this much of it says the same. */
const RENAMED = 0.6;

/** The headings that only one version has, each with the one that the same column has in the other. */
function renamedColumns(old: Page, now: Page, pairs: Map<Row, Row>): Map<string, string> {
  const saidIn = (row: Row, heading: string): string =>
    row.flatMap(({ col, text }) => (col === heading ? [text] : [])).join("\0");
  const isRenamed = (was: string, is: string): boolean => {
    const cells = [...pairs].map(([a, b]) => [saidIn(a, was), saidIn(b, is)] as const);
    const there = cells.filter(([a, b]) => a !== "" || b !== "");
    return there.filter(([a, b]) => a === b).length > there.length * RENAMED;
  };
  const came = [...now.headings.keys()].filter((heading) => !old.headings.has(heading));
  const renamed = new Map<string, string>();
  for (const was of old.headings.keys()) {
    if (now.headings.has(was)) continue;
    const is = came.findIndex((heading) => isRenamed(was, heading));
    if (is >= 0) renamed.set(was, came.splice(is, 1)[0] as string);
  }
  return renamed;
}

/** A row or a column that one version has, as one thing: not each of its texts. */
function whole(kind: "row" | "column", name: string, texts: Text[], side: 0 | 1): Finding {
  const spot = { ...(texts[0] as Text), ...boxAround(texts) };
  return {
    kind,
    what: kind === "column" ? name : "",
    where: kind === "row" ? name : "",
    before: side === 0 ? name : "",
    after: side === 1 ? name : "",
    by: 0,
    inRow: true,
    spots: side === 0 ? [spot, undefined] : [undefined, spot]
  };
}

const isCell = ({ row, col }: Text): boolean => row !== null && col !== "";

/** How a number moved. One that only one version has did so if its cell is empty in the other. */
function changeIn(
  before: Text | undefined,
  after: Text | undefined,
  isEmptied: boolean
): Change | undefined {
  if (isChart((after ?? before) as Text) || !((before && after) || isEmptied)) return undefined;
  return changeOf(before?.text ?? "", after?.text ?? "");
}

/** The same words, whatever dots and capitals they are written with. A tick and a cross are no words. */
const isSaidIn = (old: string, now: string): boolean =>
  old === now || (plain(old) !== "" && plain(old) === plain(now));

/** Two texts at one place on a page that share no words are not one that was written anew. In a cell they are. */
const isAnother = (before: Text, after: Text): boolean =>
  !isCell(after) && !isChart(after) && !areAlike(before.text, after.text);

/** One text in both versions, or in one of them; nothing for the same words in both. */
function foundIn(before: Text | undefined, after: Text | undefined, isEmptied = false): Finding[] {
  const it = (after ?? before) as Text;
  const change = changeIn(before, after, isEmptied);
  const [old = "", now = ""] = [before, after].map((one) => one?.text ?? "");
  if (!change && isSaidIn(old, now)) return [];
  if (before && after && !change && isAnother(before, after)) {
    return [...foundIn(before, undefined), ...foundIn(undefined, after)];
  }
  const found: Finding = {
    kind: change ? "number" : "words",
    what: isChart(it) ? A_CHART : it.what,
    where: it.where || (before?.where ?? ""),
    before: old,
    after: now,
    by: 0,
    ...change,
    inRow: it.row !== null,
    spots: [before, after]
  };
  return [found];
}

/** Cells that are empty in the other version, each with whether the row says its words elsewhere there. */
type Emptied = ReadonlyMap<Text, boolean>;

/** Those of one row; `called` has the columns that the other version calls something else. */
function emptiedIn(mine: Row, theirs: Row, called: ReadonlyMap<string, string>) {
  const filled = new Set(theirs.map(({ col }) => col));
  const said = theirs.map(({ text }) => plain(text)).join("\n");
  return mine
    .filter((text) => isCell(text) && !filled.has(called.get(text.col) ?? text.col))
    .map((text) => [text, said.includes(plain(text.text))] as const);
}

/** What only one version has: whole rows, whole columns, and each text that is in neither. */
function onlyIn(
  side: 0 | 1,
  texts: Text[],
  rows: Row[],
  columns: Map<string, Text[]>,
  emptied: Emptied
): Finding[] {
  const inRows = new Set(rows.flat());
  const others = texts.filter((text) => !inRows.has(text) && !columns.has(text.col));
  const alone = (text: Text): Finding[] =>
    side === 0
      ? foundIn(text, undefined, emptied.has(text))
      : foundIn(undefined, text, emptied.has(text));
  return [
    // Rows of one name are told apart by a number, which is no part of the name.
    ...rows.map((row) => whole("row", row[0]?.where.replace(/ #\d+$/, "") ?? "", row, side)),
    ...[...columns].map(([name, headings]) => whole("column", name, headings, side)),
    ...others.flatMap((text) =>
      alone(text).map((one) => ({
        ...one,
        ...(emptied.get(text) === false && { isEmptied: true as const })
      }))
    )
  ];
}

/** One look at a screen of the old version, and the same look at the new one. `telling` is kept from look to look. */
export function compareLooks(
  before: readonly Spot[],
  after: readonly Spot[],
  telling = noneYet()
): Finding[] {
  const [old, now] = [pageOf(before, telling[0]), pageOf(after, telling[1])];
  const rows = pairRows([...old.rows.values()], [...now.rows.values()]);
  const renamed = renamedColumns(old, now, rows.twins);
  const rowNow = new Map([...rows.twins].map(([a, b]) => [a[0]?.row ?? "", b[0]?.row ?? ""]));
  const { pairs, gone, came } = pairTexts(old.texts, now.texts, rowNow, renamed);
  const columns = [...renamed].map(([was, is]): Finding => {
    const [a, b] = [old.headings.get(was)?.[0], now.headings.get(is)?.[0]];
    return { ...whole("column", is, b ? [b] : [], 1), before: was, spots: [a, b] };
  });
  const calledBefore = new Map([...renamed].map(([was, is]) => [is, was]));
  const without = (mine: Page, theirs: Page) =>
    new Map(
      [...mine.headings].filter(
        ([name]) => !theirs.headings.has(name) && !renamed.has(name) && !calledBefore.has(name)
      )
    );
  const emptied: Emptied = new Map(
    [...rows.twins].flatMap(([a, b]) => [
      ...emptiedIn(a, b, renamed),
      ...emptiedIn(b, a, calledBefore)
    ])
  );
  return [
    ...pairs.flatMap(([a, b]) => foundIn(a, b)),
    ...columns,
    ...onlyIn(0, gone, ofLists(rows.gone(), rows.twins.keys(), now), without(old, now), emptied),
    ...onlyIn(1, came, ofLists(rows.came(), rows.twins.values(), old), without(now, old), emptied)
  ];
}
