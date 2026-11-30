import { ListIcon } from "@phosphor-icons/react";
import { Fragment, type MouseEvent, type ReactNode, useEffect, useRef } from "react";
import { UnreadBadge } from "@/components/Notifications/UnreadBadge";
import {
  focusRing,
  iconControl,
  sectionLinkOff,
  sectionLinkOn,
  textXs
} from "@/components/ui/reference/tokens";
import { Button } from "@/components/ui/shadcn/button";
import {
  Sheet,
  SheetClose,
  SheetContent,
  SheetTitle,
  SheetTrigger
} from "@/components/ui/shadcn/sheet";
import { cn } from "@/libs/shadcn/utils";
import { isPlainClick, type RailItem, RailMark } from "./RailItem";
import { useDrawerBackEntry } from "./useDrawerBackEntry";

const rowClasses = (active?: boolean) =>
  cn(
    // The open rail's row (`ToggleRail`), square, in the reference design's colours:
    // the current one on the selected fill, the rest grey until hovered. h-11: a
    // 44px touch target.
    "flex h-11 w-full items-center gap-3 px-3 text-left text-md transition-colors",
    active ? sectionLinkOn : sectionLinkOff,
    focusRing
  );

/** Where a plain click on a row's link leaves for, if it unloads this document. A
 *  click meant for a new tab, or one for this document, is left to the browser. */
function otherDocument(e: MouseEvent<HTMLAnchorElement>): string | null {
  if (e.defaultPrevented || e.button !== 0) return null;
  if (e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return null;
  const to = new URL(e.currentTarget.href, window.location.href);
  if (!to.protocol.startsWith("http")) return null;
  const here = window.location;
  return to.pathname === here.pathname && to.search === here.search ? null : to.href;
}

function NavRow({
  item,
  onPick,
  onPickNow,
  onLeave
}: {
  item: RailItem;
  /** Run `action` once SheetClose has closed the drawer (a button's pick). */
  onPick: (action?: () => void) => void;
  /** Close the drawer and run `action`: for a click marked handled, which SheetClose skips. */
  onPickNow: (action: () => void) => void;
  onLeave: (href: string) => void;
}) {
  const content = (
    <>
      {/* Decorative: the label names the row, and a letter mark would be read
          into it ("BBookkeeping"). */}
      <span aria-hidden='true' className='flex size-5 shrink-0 items-center justify-center'>
        <RailMark item={item} />
      </span>
      <span className='truncate'>{item.label}</span>
      {!!item.attention?.count && (
        <>
          <span className='sr-only'>, {item.attention.label}</span>
          <span
            aria-hidden='true'
            className={cn(
              "ml-auto px-1 font-semibold text-xs tabular-nums",
              item.attention.tone.tag
            )}
          >
            {item.attention.count}
          </span>
        </>
      )}
      {!!item.badge && (
        <>
          <span className='sr-only'>, {item.badge} unread</span>
          <span aria-hidden='true' className='ml-auto'>
            <UnreadBadge count={item.badge} testId={`nav-sheet-${item.testId}-unread`} />
          </span>
        </>
      )}
    </>
  );
  // SheetClose closes the drawer on every pick; for an anchor it adds a click
  // handler and the browser still follows the link. Its handler runs after the row's
  // and is skipped once the row calls `preventDefault()`, so a row that does closes
  // the drawer itself (`onPickNow`, `onLeave`).
  return (
    <SheetClose asChild>
      {item.href ? (
        <a
          href={item.href}
          onClick={(e) => {
            // An in-page entry (href and onSelect): a plain click is a pick, like a button's.
            if (item.onSelect) {
              if (!isPlainClick(e)) return;
              e.preventDefault();
              onPickNow(item.onSelect);
              return;
            }
            const to = otherDocument(e);
            if (to === null) return;
            e.preventDefault();
            onLeave(to);
          }}
          data-testid={`nav-sheet-${item.testId}`}
          aria-current={item.active ? "page" : undefined}
          className={rowClasses(item.active)}
        >
          {content}
        </a>
      ) : (
        <button
          type='button'
          onClick={() => onPick(item.onSelect)}
          data-testid={`nav-sheet-${item.testId}`}
          aria-current={item.active ? "page" : undefined}
          className={rowClasses(item.active)}
        >
          {content}
        </button>
      )}
    </SheetClose>
  );
}

function Divider() {
  return <div className='mx-3 my-2 h-px bg-border-subtle' />;
}

/** The rail's phone form: a menu button (placed in the top bar) opening a left
 *  drawer of the same entries, drawn as the open rail draws them (`ToggleRail`):
 *  the org's logo and name at the head, square rows, the apps under their title as
 *  grey marks. Below `md` the shell swaps the rail for this. */
export function ShellNavSheet({
  title,
  top,
  groups,
  groupTitles,
  footerItems,
  bottom
}: {
  title: string;
  top?: ReactNode;
  groups: RailItem[][];
  /** A title above each group, by index; none for `undefined`. */
  groupTitles?: (string | undefined)[];
  footerItems?: RailItem[];
  bottom?: ReactNode;
}) {
  const { open, show, hide, hideAndReplace } = useDrawerBackEntry();
  // A row's action waits for the drawer's history entry to go, or the page it opens
  // would sit on top of that entry and Back would stop on it. The row's click runs
  // before SheetClose's, which is what closes.
  const picked = useRef<(() => void) | undefined>(undefined);
  const onOpenChange = (next: boolean) => {
    if (next) return show();
    const action = picked.current;
    picked.current = undefined;
    hide(action);
  };
  const row = (item: RailItem) => (
    <NavRow
      key={item.key}
      item={item}
      onPick={(action) => {
        picked.current = action;
      }}
      onPickNow={hide}
      onLeave={hideAndReplace}
    />
  );
  // Widening past `md` brings the rail back; an open drawer would only cover it.
  useEffect(() => {
    if (!open) return;
    const wide = window.matchMedia?.("(min-width: 768px)");
    const onWide = () => {
      if (wide?.matches) hide();
    };
    wide?.addEventListener?.("change", onWide);
    return () => wide?.removeEventListener?.("change", onWide);
  }, [open, hide]);
  return (
    <Sheet open={open} onOpenChange={onOpenChange}>
      {/* SheetTrigger, not a bare button: Radix returns focus on close only to
          its own trigger, so without it a keyboard user lands on <body>. */}
      <SheetTrigger asChild>
        <Button
          variant='ghost'
          size='icon'
          className='-ml-1 h-9 w-9 shrink-0'
          data-testid='nav-sheet-trigger'
          aria-label='Open navigation'
        >
          <ListIcon className={iconControl} />
        </Button>
      </SheetTrigger>
      <SheetContent
        side='left'
        // No description: the title names the drawer and the rows are labeled.
        aria-describedby={undefined}
        data-testid='nav-sheet'
        className='w-3/4 max-w-72 gap-0 border-border-subtle bg-sidebar p-0'
      >
        <div className='flex h-12 shrink-0 items-center gap-2 border-border-subtle border-b px-3 pr-10'>
          {top}
          <SheetTitle className='truncate font-medium text-foreground text-md'>{title}</SheetTitle>
        </div>
        <nav className='flex min-h-0 flex-1 flex-col overflow-y-auto p-2'>
          {groups.map((group, i) => (
            <Fragment key={group[0]?.key ?? i}>
              {i > 0 && <Divider />}
              {groupTitles?.[i] && (
                <div className={cn(textXs, "truncate px-3 pt-2 pb-1 text-disabled-foreground")}>
                  {groupTitles[i]}
                </div>
              )}
              {group.map(row)}
            </Fragment>
          ))}
          {footerItems && footerItems.length > 0 && (
            <div className='mt-auto pt-2'>
              <Divider />
              {footerItems.map(row)}
            </div>
          )}
        </nav>
        {bottom && (
          <div className='flex shrink-0 items-center gap-2 border-border-subtle border-t px-3 py-2'>
            {bottom}
          </div>
        )}
      </SheetContent>
    </Sheet>
  );
}
