import type { CSSProperties, MouseEvent, Ref } from "react";
import { cn } from "@/libs/shadcn/utils";
import { formatCount } from "@/pages/admin/utils";
import type { ColumnRow } from "./ColumnPane";
import type { SelectHow } from "./useColumnKeys";

/**
 * A group heading inside a column. Presentational: the listbox owns options only, and a
 * screen reader already hears each row's own label. The heading is for the eye.
 */
export const ColumnHeading = ({
  label,
  index,
  style,
  measure
}: {
  label: string;
  index: number;
  style?: CSSProperties;
  measure?: Ref<HTMLDivElement>;
}) => (
  <div
    data-index={index}
    ref={measure}
    style={style}
    role='presentation'
    aria-hidden
    className={cn(
      "px-2 pt-3 pb-1 font-semibold text-xs text-muted-foreground uppercase tracking-eyebrow",
      index === 0 && "pt-1"
    )}
  >
    {label}
  </div>
);

/** Where an option sits in a virtual list, which holds only a window of them. */
export interface OptionPosition {
  setSize: number;
  posInSet: number;
}

/**
 * One row: an anchor carrying `role="option"` (see `ColumnPane` for why both).
 *
 * A plain click is a selection; a modified or middle click is left to the browser —
 * ⌘/ctrl for a new tab, shift for a new window — so the href is not decoration.
 */
export const ColumnOption = ({
  row,
  index,
  selected,
  tabStop,
  position,
  testId,
  style,
  onSelect
}: {
  row: ColumnRow;
  /** The item's index in the column's drawn list, for the virtualizer. */
  index: number;
  selected: boolean;
  /** Exactly one per column: the selection, or the first row when there is none. */
  tabStop: boolean;
  position?: OptionPosition;
  testId: string;
  style?: CSSProperties;
  onSelect: (id: string, how: SelectHow) => void;
}) => {
  const pick = (event: MouseEvent<HTMLAnchorElement>) => {
    if (event.metaKey || event.ctrlKey || event.shiftKey || event.button !== 0) return;
    event.preventDefault();
    onSelect(row.id, "pointer");
  };
  return (
    <a
      data-index={index}
      style={style}
      href={row.href}
      role='option'
      aria-selected={selected}
      aria-setsize={position?.setSize}
      aria-posinset={position?.posInSet}
      tabIndex={tabStop ? 0 : -1}
      onClick={pick}
      data-row-id={row.id}
      // The real id stays on `data-row-id`; the testid is its selector-safe spelling. An
      // app's id is `org/slug`, and an unquoted CSS attribute selector cannot hold a `/`.
      data-testid={testId}
      className={cn(
        "flex h-8 w-full items-center gap-2 px-2 text-muted-foreground text-xs transition-colors",
        "hover:bg-accent hover:text-foreground",
        "focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring",
        "aria-selected:bg-accent aria-selected:text-foreground",
        "group-focus-within/col:aria-selected:bg-muted group-focus-within/col:aria-selected:font-medium"
      )}
    >
      {row.children}
    </a>
  );
};

/** "N of M", and "loading more" while a next page is on its way. */
export const ColumnFooter = ({
  shown,
  total,
  loadingMore,
  testId
}: {
  shown: number;
  total: number | undefined;
  loadingMore: boolean;
  testId: string;
}) => {
  const counted = total !== undefined && shown > 0 && total !== shown;
  if (!counted && !loadingMore) return null;
  return (
    <div
      className='shrink-0 border-t px-2 py-1 text-muted-foreground text-xs tabular-nums'
      data-testid={testId}
      aria-live='polite'
    >
      {counted && `${formatCount(shown)} of ${formatCount(total)}`}
      {loadingMore && (counted ? " · loading more…" : "Loading more…")}
    </div>
  );
};
