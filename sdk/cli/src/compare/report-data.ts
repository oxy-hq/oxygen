/**
 * What the page of the report is given: the pictures of each screen that
 * differs, and each thing there is to say with its places on them.
 */

import type { Comparison } from "./compare.js";
import { changeLine, count, cut, many, moveOf, quoted, waysLine } from "./say.js";
import type { Both, Box, Line, ReportData } from "./shapes.js";
import type { Spot } from "./spot.js";
import { type Change, isSame, sameScreens } from "./summary.js";
import type { Found, ScreenWalk, Walk } from "./walk.js";

const AS_IT_OPENS = "As it opens";
/** A switch may say a whole sentence. */
const LONGEST_LABEL = 40;

const boxOf = (spot: Spot | undefined): Box =>
  spot ? [spot.x, spot.y, spot.width, spot.height] : null;

const boxesOf = ({ spots }: Pick<Found, "spots">): Both<Box> => [boxOf(spots[0]), boxOf(spots[1])];

/** What an entry says of its place besides the name of its row. */
function sayingOf(one: Found): string {
  if (one.kind === "row") return "";
  const isBoth = one.kind === "number" || (one.before !== "" && one.after !== "");
  return isBoth ? moveOf(one) : quoted(one.before || one.after);
}

function lineOf(change: Change, views: string[]): Line {
  const isNumber = change.kind === "number";
  return {
    title: isNumber ? change.name : changeLine(change),
    detail: isNumber ? waysLine(change) : "",
    entries: change.found.map((one) => ({
      where: one.where,
      move: sayingOf(one),
      view: views.indexOf(one.view),
      boxes: boxesOf(one)
    }))
  };
}

export function reportData({ screens, ...comparison }: Comparison, walk: Walk): ReportData {
  const { app, before, after, above, notes } = comparison;
  const differing = screens.flatMap((screen, at) => {
    const { views } = walk.screens[at] as ScreenWalk;
    if (isSame(screen)) return [];
    const moved = screen.changes.flatMap(({ kind, found }) => (kind === "number" ? found : []));
    return [
      {
        label: screen.label,
        detail: moved.length > 0 ? count(moved.length) : screen.changes.length > 0 ? "words" : "",
        views: views.map(({ label, marks, pictures }) => ({
          label: cut(label, LONGEST_LABEL) || AS_IT_OPENS,
          pictures,
          marks: marks.map(boxesOf)
        })),
        lines: screen.changes.map((change) =>
          lineOf(
            change,
            views.map(({ label }) => label)
          )
        ),
        trouble: screen.trouble
      }
    ];
  });
  const alone = walk.alone.map(({ label, version, picture }) => ({
    label,
    detail: version === 1 ? "new screen" : "gone",
    views: [
      {
        label: AS_IT_OPENS,
        pictures: [version === 0 ? picture : null, version === 1 ? picture : null] as const,
        marks: []
      }
    ],
    lines: [],
    trouble: []
  }));
  return {
    app,
    versions: [before.name, after.name],
    above,
    screens: [...differing, ...alone],
    same: sameScreens(screens).map(([says, those]) => [
      says,
      those.map(({ label, numbers }) => `${label} (${many(numbers.compared, "number")})`)
    ]),
    notes
  };
}
