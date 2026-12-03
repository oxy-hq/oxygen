import { defaultRangeExtractor, type Range } from "@tanstack/react-virtual";

/**
 * How many rows a column holds before it draws only the ones in view.
 *
 * Under it every row is in the DOM, which is simpler and what every column was before;
 * the same size the custom-app registry was paged at. Over it, the column virtualizes.
 */
export const VIRTUALIZE_AT = 100;

/** How close to the bottom, in pixels, a paging column asks for its next page. */
export const REACH_END_PX = 320;

/** What a column draws, in order: its rows, with a heading before each new group. */
export type ColumnItem =
  | { kind: "heading"; key: string; label: string }
  | { kind: "row"; key: string; index: number };

export function columnItems(rows: readonly { id: string; group?: string }[]): ColumnItem[] {
  const items: ColumnItem[] = [];
  rows.forEach((row, index) => {
    if (row.group && row.group !== rows[index - 1]?.group) {
      items.push({ kind: "heading", key: `group:${row.group}:${index}`, label: row.group });
    }
    items.push({ kind: "row", key: `row:${row.id}`, index });
  });
  return items;
}

/**
 * The rendered range, plus the one item that must always exist: the column's tab stop.
 *
 * A roving tabindex puts exactly one row in the tab order. If a virtual list scrolled it
 * away, the column would have no tab stop at all — Tab would skip it, and the rail's
 * ←/→ (`useRailFocus`, which focuses `[tabindex="0"]`) would find nothing to move to.
 */
export function pinnedRange(range: Range, pin: number): number[] {
  const visible = defaultRangeExtractor(range);
  if (pin < 0 || pin >= range.count || visible.includes(pin)) return visible;
  return [...visible, pin].sort((a, b) => a - b);
}

/** Is a scroller within `REACH_END_PX` of its bottom. */
export function nearEnd(el: Pick<HTMLElement, "scrollTop" | "scrollHeight" | "clientHeight">) {
  return el.scrollHeight - el.scrollTop - el.clientHeight < REACH_END_PX;
}
