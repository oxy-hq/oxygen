import type { CSSProperties, ReactNode } from "react";
import { cn } from "@/libs/shadcn/utils";
import { ColumnFooter, ColumnHeading, ColumnOption } from "./ColumnRowParts";
import { VIRTUALIZE_AT } from "./columnItems";
import { type SelectHow, useColumnKeys } from "./useColumnKeys";
import { useColumnList } from "./useColumnList";

export interface ColumnRow {
  id: string;
  /** What type-ahead matches, and what a screen reader reads. */
  label: string;
  /** Where this row leads, so ⌘-click still opens it in a tab. */
  href: string;
  children: ReactNode;
  /**
   * The group this row belongs to. A heading is drawn above the first row of each group
   * that has one, so a column can hold two kinds of row (the OLTP browser's provisioned
   * orgs, then the ones with no database) without becoming two listboxes the arrow keys
   * would have to jump between.
   */
  group?: string;
}

/**
 * One tier of a column browser: a label, a scrolling list, one selection. The kit's
 * fifth primitive (`pages/admin/CLAUDE.md`), shared by every column-browser page.
 *
 * **Rows are anchors carrying `role="option"`.** Both halves are load-bearing and they
 * pull against each other. The anchor is for the mouse — an operator ⌘-clicks an app to
 * open it beside the one they are in, and copies a row's link into a ticket, which is why
 * `FleetRow` is a link too. The option role is for the keyboard and for assistive tech,
 * because what this is, behaviourally, is a listbox: one selection, arrow keys, type-ahead.
 * A plain click is intercepted and handled as a selection; a modified or middle click is
 * left to the browser, so the href is not decoration.
 *
 * **The selection is drawn twice over.** A column that does not have focus shows its
 * selection faintly (`bg-accent`) and the focused column shows its own strongly
 * (`bg-muted`) — Finder's behaviour, and the thing that tells you which of three
 * highlighted rows your arrow keys are about to move. Both are theme tokens; no colour
 * is introduced, because on this surface colour means something is wrong.
 *
 * **Past {@link VIRTUALIZE_AT} rows only what is in view is drawn.** A column of every
 * org on a deployment a hundred times today's is thousands of anchors, each with its own
 * children; mounting them all is what made a column slow to open and slow to scroll. The
 * keyboard is unchanged, because it works on indexes (`useColumnKeys` reads the labels,
 * not the DOM). Two things had to be kept true by hand: the **tab stop** (the selected
 * row, or the first) is always drawn, pinned into the rendered range, so Tab still
 * reaches the column and `useRailFocus` still finds `[tabindex="0"]`; and the selected
 * row is **scrolled to by index**, since the DOM node to scroll may not exist yet.
 *
 * **"N of M" when the column is not the whole list.** `total` is how many there are —
 * before a filter, or on the server when the column pages (`onReachEnd`) — and a
 * footer states the difference, so a partial column never reads as a complete one.
 */
export const ColumnPane = ({
  id,
  label,
  depth,
  width,
  rows,
  selectedId,
  empty,
  onSelect,
  onLeaveColumn,
  total,
  onReachEnd,
  loadingMore = false,
  minWidth,
  testIdPrefix = "admin-apps-browser"
}: {
  /** Testid suffix and accessible name stem: `orgs`, `apps`, `pages`. */
  id: string;
  label: string;
  /** Which tier this is, so the rail can move focus between columns by number. */
  depth: number;
  /**
   * A Tailwind width class — the tiers are deliberately different widths, and the two
   * that hold identities grow at `2xl`.
   *
   * **Fixed, not fluid, and that is the Finder part.** A column whose width tracks the
   * viewport makes every row reflow when the window moves, and the whole value of this
   * shape is that a row stays where your eye left it. But fixed at one width wastes a
   * 27-inch screen: measured at 2560px, the Apps tier was still truncating
   * `Authz Differe…` with about 900px of the pane standing empty. So the tiers step up
   * once, at `2xl`, rather than tracking anything.
   */
  width: string;
  rows: readonly ColumnRow[];
  selectedId: string | null;
  /** One line for a tier that legitimately has nothing in it. */
  empty: string;
  onSelect: (id: string, how: SelectHow) => void;
  onLeaveColumn: (delta: -1 | 1) => void;
  /**
   * How many rows there are in all: before the filter box narrowed them, or on the
   * server when only some pages have arrived. A footer says "N of M" whenever it
   * differs from what is drawn. Omit it for a column that always holds everything.
   */
  total?: number;
  /** Ask for the next page; called as the list nears its end. Omit for a whole list. */
  onReachEnd?: () => void;
  /** A next page is on its way, so the footer says so. */
  loadingMore?: boolean;
  /**
   * How narrow this tier may get (a Tailwind `min-w-*`) before the rail scrolls. Give it
   * to a tier whose rows truncate with a title — the first one, usually — so a rail that
   * is a little short of room narrows that tier rather than cutting it mid-word.
   */
  minWidth?: string;
  /** Whose browser this column is in, so two surfaces' testids cannot collide. */
  testIdPrefix?: string;
}) => {
  const index = rows.findIndex((r) => r.id === selectedId);
  const list = useColumnList({ rows, index, onReachEnd });
  const onKeyDown = useColumnKeys({
    labels: rows.map((r) => r.label),
    index,
    onPick: (next) => {
      list.wantFocus(rows[next].id);
      onSelect(rows[next].id, "key");
    },
    onLeaveColumn
  });

  const renderItem = (i: number, style?: CSSProperties) => {
    const item = list.items[i];
    if (item.kind === "heading") {
      return (
        <ColumnHeading
          key={item.key}
          label={item.label}
          index={i}
          style={style}
          measure={list.virtual ? list.virtualizer.measureElement : undefined}
        />
      );
    }
    const row = rows[item.index];
    return (
      <ColumnOption
        key={item.key}
        row={row}
        index={i}
        style={style}
        selected={row.id === selectedId}
        tabStop={index < 0 ? item.index === 0 : row.id === selectedId}
        position={
          list.virtual ? { setSize: total ?? rows.length, posInSet: item.index + 1 } : undefined
        }
        testId={`${testIdPrefix}-row-${id}-${row.id.replaceAll("/", "-")}`}
        onSelect={onSelect}
      />
    );
  };

  return (
    <div
      data-browser-depth={depth}
      data-testid={`${testIdPrefix}-column-${id}`}
      className={cn(
        "flex min-h-0 flex-col border-r",
        width,
        minWidth ? ["shrink", minWidth] : "shrink-0"
      )}
    >
      <div className='font-semibold shrink-0 border-b px-2 py-1.5 text-xs text-muted-foreground uppercase tracking-eyebrow'>
        {label}
      </div>
      {rows.length === 0 ? (
        <p className='px-2 py-2 text-muted-foreground text-xs'>{empty}</p>
      ) : (
        // A `div` rather than a `ul`: a `ul`'s children have to be `li`s, and an `li`
        // between the listbox and its options breaks the ownership a listbox needs.
        <div
          ref={list.listRef}
          role='listbox'
          aria-label={label}
          onKeyDown={onKeyDown}
          onBlur={list.onBlur}
          onScroll={list.onScroll}
          data-virtual={list.virtual || undefined}
          className={cn(
            "group/col relative min-h-0 flex-1 overflow-y-auto",
            list.virtual ? "px-1" : "p-1"
          )}
        >
          {list.virtual ? (
            <div className='relative w-full' style={{ height: list.virtualizer.getTotalSize() }}>
              {list.virtualizer.getVirtualItems().map((v) =>
                renderItem(v.index, {
                  position: "absolute",
                  top: 0,
                  left: 0,
                  width: "100%",
                  transform: `translateY(${v.start}px)`
                })
              )}
            </div>
          ) : (
            list.items.map((_, i) => renderItem(i))
          )}
        </div>
      )}
      <ColumnFooter
        shown={rows.length}
        total={total}
        loadingMore={loadingMore}
        testId={`${testIdPrefix}-column-${id}-count`}
      />
    </div>
  );
};
