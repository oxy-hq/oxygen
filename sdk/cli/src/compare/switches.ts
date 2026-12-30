/**
 * The switches of a screen that both versions have, as tabs and filters, known
 * by what is written on them: `All 59` is `All 61` in the other version.
 */

import { readingOf } from "./reading.js";
import type { Both, Switch } from "./shapes.js";

/** Where a group of switches is on a page. */
interface Place {
  /** The names of all the switches in it. */
  among: string[];
  /** Which of the groups with these names it is: two cards may have the same switches. */
  nth: number;
}

/** One view of a screen, by the switch that shows it. */
export interface SwitchView {
  name: string;
  /** Where that switch is in each version. */
  places: Both<Place>;
  label: string;
  /** Whether both versions show it when the screen opens. */
  isFirst: boolean;
  /** The view that this switch came up with; there is none for one that is there when the screen opens. */
  within?: SwitchView;
}

/** `7d` and `30d` are told apart by their numbers; `All 59` is known by its word. */
function namesOf(switches: Switch[]): string[] {
  const shapes = switches.map(({ label }) => readingOf(label).shape);
  return switches.map(({ label }, at) => {
    const shape = shapes[at] ?? "";
    return shapes.indexOf(shape) === shapes.lastIndexOf(shape) ? shape : label;
  });
}

const isMenu = ({ length }: { length: number }): boolean => length === 1;

/** The groups with most of these names; where there is none, two switches may have become four, or four two. */
function groupsWith(groups: Switch[][], names: string[]): Switch[][] {
  const withMost = (ofBoth: (mine: number, theirs: number) => number) =>
    groups.filter((group) => {
      const shared = namesOf(group).filter((name) => names.includes(name)).length;
      return isMenu(group) === isMenu(names) && shared > ofBoth(names.length, group.length) / 2;
    });
  const same = withMost(Math.max);
  return same.length > 0 ? same : withMost(Math.min);
}

/** The heading of the card it is in, whatever number is in it. */
const cardOf = ([one]: Switch[]): string => readingOf(one?.card ?? "").shape;

/**
 * Each new group with the old one that it is: in the card with the same heading,
 * and then any that is left, as a card may be called something else now.
 */
function twinsOf([before, after]: Both<Switch[][]>): Map<Switch[], Switch[]> {
  const twins = new Map<Switch[], Switch[]>();
  const left = new Set(before);
  for (const isInAny of [false, true]) {
    for (const group of after.filter((one) => !twins.has(one))) {
      const those = [...left].filter((old) => isInAny || cardOf(old) === cardOf(group));
      const [twin] = groupsWith(those, namesOf(group));
      if (!twin) continue;
      twins.set(group, twin);
      left.delete(twin);
    }
  }
  return twins;
}

function placeOf(group: Switch[], groups: Switch[][]): Place {
  const among = namesOf(group);
  return { among, nth: groupsWith(groups, among).indexOf(group) };
}

const viewsOf = (group: Switch[], places: Both<Place>): SwitchView[] =>
  group.map(({ label, on }, at) => ({
    name: places[1].among[at] ?? "",
    places,
    label,
    isFirst: on
  }));

/** The views that both versions have, group by group. */
export function sharedViews([before, after]: Both<Switch[][]>): SwitchView[][] {
  const twins = twinsOf([before, after]);
  const groups = after.map((group) => {
    const twin = twins.get(group);
    if (!twin || isMenu(group)) return [];
    return viewsOf(group, [placeOf(twin, before), placeOf(group, after)]).flatMap((view) => {
      const old = switchFor(before, view, 0);
      return old ? [{ ...view, isFirst: view.isFirst && old.on }] : [];
    });
  });
  return groups.filter((views) => views.some(({ isFirst }) => !isFirst));
}

/** The views of the switches that both have in the view `within`, and that were not `there` before. */
export function viewsInside(within: SwitchView, now: Both<Switch[][]>, there: Switch[][]) {
  const all = within.within ? [] : sharedViews(now);
  const came = all.filter((views) => !views.some((view) => switchFor(there, view, 1)));
  return came.map((of) => of.map((x) => ({ ...x, label: `${within.label}, ${x.label}`, within })));
}

/** The views of these switches that the others have not, but for what is there from the start; and what is in the menus. */
export function ownViews(mine: Switch[][], others: Switch[][]): SwitchView[] {
  const twins = twinsOf([others, mine]);
  return mine.flatMap((group) => {
    const place = placeOf(group, mine);
    const theirs = isMenu(group) ? [] : namesOf(twins.get(group) ?? []);
    return viewsOf(group, [place, place]).filter(
      ({ name, isFirst }) => !isFirst && !theirs.includes(name)
    );
  });
}

/** The switch that shows this view, among those the page of that version has now. */
export function switchFor(
  groups: Switch[][],
  { name, places }: SwitchView,
  version: 0 | 1
): Switch | undefined {
  const { among, nth } = places[version];
  const group = groupsWith(groups, among)[nth] ?? [];
  return group[namesOf(group).indexOf(name)];
}
