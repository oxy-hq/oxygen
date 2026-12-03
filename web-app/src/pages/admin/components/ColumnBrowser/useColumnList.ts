import { useVirtualizer } from "@tanstack/react-virtual";
import {
  type FocusEvent,
  type UIEvent,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef
} from "react";
import { type ColumnItem, columnItems, nearEnd, pinnedRange, VIRTUALIZE_AT } from "./columnItems";

/** A row is `h-8`; a group heading is about this tall. Both are measured once drawn. */
const ROW_PX = 32;
const HEADING_PX = 28;
/** The list's own vertical padding (`p-1`), which the virtualizer has to know about. */
const PAD_PX = 4;

/**
 * How a column's list behaves: what it draws, where it scrolls, where focus goes, and
 * when it asks for more. `ColumnPane` is the markup; this is the behaviour, so each rule
 * below is stated once.
 */
export function useColumnList({
  rows,
  index,
  onReachEnd
}: {
  rows: readonly { id: string; group?: string }[];
  /** The selected row, or `-1`. */
  index: number;
  onReachEnd: (() => void) | undefined;
}) {
  const items = useMemo(() => columnItems(rows), [rows]);
  const virtual = rows.length > VIRTUALIZE_AT;
  const listRef = useRef<HTMLDivElement>(null);
  const itemOf = (rowIndex: number) =>
    items.findIndex((it) => it.kind === "row" && it.index === rowIndex);
  // The tab stop (the selection, or the first row) is pinned into the rendered range,
  // so it exists in the DOM however far the list has scrolled.
  const stopItem = itemOf(Math.max(index, 0));
  const virtualizer = useVirtualizer({
    count: virtual ? items.length : 0,
    getScrollElement: () => listRef.current,
    estimateSize: (i) => (items[i]?.kind === "heading" ? HEADING_PX : ROW_PX),
    getItemKey: (i) => items[i]?.key ?? i,
    overscan: 12,
    paddingStart: PAD_PX,
    paddingEnd: PAD_PX,
    rangeExtractor: useCallback(
      (range: Parameters<typeof pinnedRange>[0]) => pinnedRange(range, stopItem),
      [stopItem]
    )
  });

  // **The selected row is brought into view, inside the list only.** `scrollIntoView`
  // also scrolls every scrolling ancestor — the rail, horizontally — so the list's own
  // `scrollTop` is set, and nothing else moves. Re-run when the selection moves or the
  // list changes size under it, not on every render: a user scrolling the column away
  // from the selection must be left alone.
  // biome-ignore lint/correctness/useExhaustiveDependencies: deliberately narrower, see above
  useLayoutEffect(() => {
    const list = listRef.current;
    if (!list || index < 0) return;
    if (virtual) {
      virtualizer.scrollToIndex(itemOf(index), { align: "auto" });
      return;
    }
    const option = list.querySelector<HTMLElement>(`[data-row-id="${CSS.escape(rows[index].id)}"]`);
    if (option) keepInView(list, option);
  }, [index, virtual, rows.length]);

  // **Focus follows a keyboard selection.** A roving tabindex means exactly one row is
  // focusable, so after an arrow key moves the selection the old row would keep the
  // focus ring while the new one holds the only tab stop, and a screen reader would
  // announce nothing. Only the keyboard asks (`wantFocus`), so a selection made
  // elsewhere — a click in another column, the path bar, a pasted URL — never steals
  // focus. The intent is carried out once the row exists: in a virtual list an End that
  // jumps three thousand rows unmounts the focused row in the same commit, and asking
  // "does this list hold focus?" afterwards finds the body.
  const focusWanted = useRef<string | null>(null);
  useEffect(() => {
    const id = focusWanted.current;
    if (id === null) return;
    const option = listRef.current?.querySelector<HTMLElement>(`[data-row-id="${CSS.escape(id)}"]`);
    if (!option) return;
    focusWanted.current = null;
    // `preventScroll`: the list scrolled itself above; a browser scroll would move the rail.
    if (option !== document.activeElement) option.focus({ preventScroll: true });
  });
  // Only a move to somewhere else drops the intent. A row a virtual list unmounts may
  // blur with no `relatedTarget`, and that is the case the intent exists to recover from.
  const onBlur = (event: FocusEvent<HTMLDivElement>) => {
    const to = event.relatedTarget;
    if (to && !event.currentTarget.contains(to)) focusWanted.current = null;
  };

  const reachEnd = useRef(onReachEnd);
  reachEnd.current = onReachEnd;
  const onScroll = (event: UIEvent<HTMLDivElement>) => {
    if (reachEnd.current && nearEnd(event.currentTarget)) reachEnd.current();
  };
  // A first page that does not fill the column never scrolls, so it would never ask.
  // biome-ignore lint/correctness/useExhaustiveDependencies: re-check whenever the row count changes
  useEffect(() => {
    const list = listRef.current;
    if (list && reachEnd.current && list.scrollHeight <= list.clientHeight) reachEnd.current();
  }, [rows.length]);

  return {
    items: items as readonly ColumnItem[],
    virtual,
    virtualizer,
    listRef,
    wantFocus: (id: string) => {
      focusWanted.current = id;
    },
    onBlur,
    onScroll
  };
}

/** Scroll `list` (and only `list`) so `option` is fully visible, moving as little as possible. */
function keepInView(list: HTMLElement, option: HTMLElement) {
  const top = option.offsetTop;
  const bottom = top + option.offsetHeight;
  if (top < list.scrollTop) list.scrollTop = top;
  else if (bottom > list.scrollTop + list.clientHeight) {
    list.scrollTop = bottom - list.clientHeight;
  }
}
