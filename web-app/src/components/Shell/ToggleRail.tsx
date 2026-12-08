import { SidebarSimpleIcon } from "@phosphor-icons/react";
import { Fragment, type ReactNode, useState } from "react";
import {
  focusRing,
  focusRingInset,
  iconControl,
  sectionLinkOff,
  sectionLinkOn,
  textXs
} from "@/components/ui/reference/tokens";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/shadcn/tooltip";
import { cn } from "@/libs/shadcn/utils";
import { isPlainClick, type RailItem, RailMark } from "./RailItem";

/**
 * The rail, the reference design's: it opens and closes from a toggle at its
 * head and narrows the page while open, rather than opening on hover.
 *
 * - Closed, 48px: marks only. Each names itself in a hint to its right on
 *   hover, and to a screen reader always (the name is in the row, hidden).
 * - The customer's logo heads it. While the pointer is anywhere on the rail
 *   (or the toggle has keyboard focus) the logo turns into the toggle.
 * - Open, 224px: each row shows its name; the head shows the logo, the
 *   customer's name and the toggle at the far end; the apps get a title.
 * - Whether it is open is remembered in this browser.
 *
 * Transcribed from oxy-hq/reference-app `src/views/parts/HomeRail.tsx`
 * (branch design/home-match-oxygen) onto the shell's real entries.
 */

/** Where this browser remembers the rail open: the SDK rail's key and format
 *  (`"true"` / `"false"`, `@oxy-hq/sdk/shell` `RAIL_EXPANDED_KEY`), so an app
 *  served from this origin opens its rail as it was left here, and back. */
const RAIL_EXPANDED_KEY = "oxy.shell-rail.expanded";

function readOpen(): boolean {
  try {
    return window.localStorage.getItem(RAIL_EXPANDED_KEY) === "true";
  } catch {
    return false;
  }
}

function writeOpen(open: boolean) {
  try {
    window.localStorage.setItem(RAIL_EXPANDED_KEY, String(open));
  } catch {
    // Private mode or full storage: the choice lasts for this page only.
  }
}

/** The rail's open state, remembered in this browser. */
export function useRailOpen(): [boolean, () => void] {
  const [open, setOpen] = useState(readOpen);
  const toggle = () =>
    setOpen((was) => {
      writeOpen(!was);
      return !was;
    });
  return [open, toggle];
}

/** A closed rail's hint, to the right of the control; open, the name is on the row, so none.
 *  `open` / `onOpenChange` let an entry close it itself (see `Entry`). */
function Hint({
  label,
  show,
  open,
  onOpenChange,
  children
}: {
  label: string;
  show: boolean;
  open?: boolean;
  onOpenChange?: (open: boolean) => void;
  children: ReactNode;
}) {
  if (!show) return children;
  return (
    <Tooltip delayDuration={300} open={open} onOpenChange={onOpenChange}>
      <TooltipTrigger asChild>{children}</TooltipTrigger>
      <TooltipContent side='right' sideOffset={6}>
        {label}
      </TooltipContent>
    </Tooltip>
  );
}

/** An entry's attention count: open, a square count after the name; closed, a dot on the
 *  mark (round, the one shape a dot keeps). Both are decoration: the words are in the
 *  hint and in the row's hidden label, so a screen reader hears them once. */
function Attention({ item, open }: { item: RailItem; open: boolean }) {
  const a = item.attention;
  if (!a || a.count <= 0) return null;
  if (open) {
    return (
      <span
        aria-hidden
        data-testid={a.testId}
        title={a.label}
        className={cn("shrink-0 px-1 font-semibold text-xs tabular-nums", a.tone.tag)}
      >
        {a.count}
      </span>
    );
  }
  return (
    <span
      aria-hidden
      data-testid={a.testId && `${a.testId}-dot`}
      className={cn("pointer-events-none absolute top-1 right-1 size-1.5 rounded-full", a.tone.dot)}
    />
  );
}

/** One entry: a 32px square while closed, a row with its name once open. */
function Entry({ item, open }: { item: RailItem; open: boolean }) {
  // The closed rail's hint, held here: an in-page link's click is marked handled (so the
  // browser does not follow it), and Radix's trigger then skips its own close on click,
  // so after Enter on a focused entry the hint stayed up over the new page.
  const [hint, setHint] = useState(false);
  const words = item.attention?.count ? `${item.label}, ${item.attention.label}` : item.label;
  const className = cn(
    "relative flex h-8 shrink-0 items-center text-left transition-colors",
    open ? "w-full justify-start gap-2 px-1.5" : "w-8 justify-center",
    item.active ? sectionLinkOn : sectionLinkOff,
    // Inset, as the SDK draws a row's ring inside a column that clips (`oxy-ui-focus-inset`):
    // the groups scroll, and an outside ring lost its sides and the end rows' edges.
    focusRingInset
  );
  const content = (
    <>
      {/* Decorative, as in the nav sheet: the label names the entry, and a letter mark
          would be read into it ("BBookkeeping"). */}
      <span aria-hidden='true' className='flex size-5 shrink-0 items-center justify-center'>
        <RailMark item={item} />
      </span>
      <span className={open ? "min-w-0 flex-1 truncate text-md" : "sr-only"}>
        {item.label}
        {item.attention?.count ? <span className='sr-only'>, {item.attention.label}</span> : null}
      </span>
      <Attention item={item} open={open} />
    </>
  );
  const common = {
    "data-testid": item.testId,
    "aria-current": item.active ? ("page" as const) : undefined,
    onPointerEnter: item.onIntent,
    onFocus: item.onIntent,
    className
  };
  const onSelect = item.onSelect;
  return (
    <Hint label={words} show={!open} open={hint} onOpenChange={setHint}>
      {item.href ? (
        <a
          href={item.href}
          onClick={
            onSelect
              ? (e) => {
                  if (!isPlainClick(e)) return;
                  e.preventDefault();
                  setHint(false);
                  onSelect();
                }
              : undefined
          }
          {...common}
        >
          {content}
        </a>
      ) : (
        <button type='button' onClick={item.onSelect} {...common}>
          {content}
        </button>
      )}
    </Hint>
  );
}

/** The open / close control, in the 32px cell an entry takes. */
function Toggle({
  open,
  onToggle,
  children
}: {
  open: boolean;
  onToggle: () => void;
  children: ReactNode;
}) {
  const label = open ? "Collapse sidebar" : "Expand sidebar";
  return (
    <Hint label={label} show>
      <button
        type='button'
        onClick={onToggle}
        aria-label={label}
        aria-expanded={open}
        data-testid='shell-rail-toggle'
        className={cn(
          "group/toggle flex size-8 shrink-0 items-center justify-center text-subtle-foreground transition-colors hover:bg-row-hover hover:text-foreground",
          focusRing
        )}
      >
        {children}
      </button>
    </Hint>
  );
}

/** A hairline between the rail's groups. */
function Divider({ open }: { open: boolean }) {
  return (
    <span
      aria-hidden
      className={cn("my-1 h-px shrink-0 bg-border-subtle", open ? "w-full" : "w-5")}
    />
  );
}

/** The head: the logo, which turns into the toggle on hover; open, the name and the toggle beside it. */
function Head({
  open,
  onToggle,
  logo,
  name
}: {
  open: boolean;
  onToggle: () => void;
  logo: ReactNode;
  name: string;
}) {
  const icon = <SidebarSimpleIcon className={iconControl} aria-hidden />;
  if (open) {
    return (
      <div className='flex h-8 w-full shrink-0 items-center gap-2 pl-1'>
        <span className='flex size-7 shrink-0 items-center justify-center'>{logo}</span>
        <span
          className='min-w-0 flex-1 truncate font-medium text-foreground text-md'
          data-testid='shell-rail-name'
        >
          {name}
        </span>
        <Toggle open onToggle={onToggle}>
          {icon}
        </Toggle>
      </div>
    );
  }
  return (
    <Toggle open={false} onToggle={onToggle}>
      <span className='flex group-hover/rail:hidden group-focus-visible/toggle:hidden'>{logo}</span>
      <span className='hidden group-hover/rail:flex group-focus-visible/toggle:flex'>{icon}</span>
    </Toggle>
  );
}

/** The rail's groups, top down: a hairline between them and, open, each one's title. */
function Groups({
  open,
  groups,
  groupTitles,
  scrollLast
}: {
  open: boolean;
  groups: RailItem[][];
  groupTitles?: (string | undefined)[];
  /** The apps can be many: the last group scrolls, the head and foot stay. */
  scrollLast: boolean;
}) {
  const align = open ? "items-stretch" : "items-center";
  const shown = groups.filter((g) => g.length > 0);
  return shown.map((group, i) => {
    const title = groupTitles?.[groups.indexOf(group)];
    const last = i === shown.length - 1;
    return (
      <Fragment key={group[0]?.key ?? i}>
        {i > 0 && <Divider open={open} />}
        {open && title && (
          <div
            className={cn(textXs, "shrink-0 truncate px-1.5 pt-2 pb-1 text-disabled-foreground")}
          >
            {title}
          </div>
        )}
        <div
          role='group'
          aria-label={title}
          className={cn(
            "flex flex-col gap-1",
            scrollLast && last && "min-h-0 overflow-y-auto overflow-x-hidden",
            align
          )}
        >
          {group.map((item) => (
            <Entry key={item.key} item={item} open={open} />
          ))}
        </div>
      </Fragment>
    );
  });
}

export function ToggleRail({
  open,
  onToggle,
  logo,
  name,
  groups,
  groupTitles,
  footerItems,
  bottom,
  scroll = "last"
}: {
  open: boolean;
  onToggle: () => void;
  /** The customer's logo, 28px: a customer's logo is usually a badge with its own margin,
   *  so at the design mark's 20px it read much smaller than the mark (Mars, 23 Nov). */
  logo: ReactNode;
  /** The customer's name, beside the logo while open. */
  name: string;
  /** The rail's groups, top down, a hairline between them. The last one scrolls, or
   *  all of them together with `scroll="all"`. */
  groups: RailItem[][];
  /** What scrolls when the groups outgrow the rail: the last group (the apps), or all. */
  scroll?: "last" | "all";
  /** A title per group, by index, shown above it while open. */
  groupTitles?: (string | undefined)[];
  /** Pinned to the foot: the system zone. */
  footerItems?: RailItem[];
  /** Under the system zone: the account menu. */
  bottom?: ReactNode;
}) {
  const align = open ? "items-stretch" : "items-center";
  return (
    <nav
      aria-label='Oxygen'
      data-testid='shell-rail'
      data-open={open || undefined}
      className={cn(
        // `overflow-x-clip`, not `hidden`: the rows are cut while the width eases, and the
        // column does not become a scroll container of its own.
        "group/rail h-full shrink-0 overflow-x-clip border-border-subtle border-r bg-sidebar transition-[width] motion-reduce:transition-none",
        // Opening arrives (ease-out, base); closing departs, faster (ease-in, fast) — the
        // pair the SDK rail eases on, off the shared motion tokens, so the rail moves the
        // same way in the web-app and in every OxyShell app.
        open
          ? "w-56 duration-(--duration-base) ease-out"
          : "w-12 duration-(--duration-fast) ease-in"
      )}
    >
      <div className={cn("flex h-full flex-col gap-1 py-2", open ? "px-2" : "px-1", align)}>
        <Head open={open} onToggle={onToggle} logo={logo} name={name} />
        {scroll === "all" ? (
          // Every group in one column that scrolls between the head and the foot: a rail of
          // many short groups (the admin console's) runs past a laptop's height.
          <div
            className={cn("flex min-h-0 flex-col gap-1 overflow-y-auto overflow-x-hidden", align)}
          >
            <Groups open={open} groups={groups} groupTitles={groupTitles} scrollLast={false} />
          </div>
        ) : (
          <Groups open={open} groups={groups} groupTitles={groupTitles} scrollLast />
        )}
        <div className={cn("mt-auto flex shrink-0 flex-col gap-1 pt-2", align)}>
          {footerItems && footerItems.length > 0 && (
            <>
              <Divider open={open} />
              {footerItems.map((item) => (
                <Entry key={item.key} item={item} open={open} />
              ))}
            </>
          )}
          {bottom}
        </div>
      </div>
    </nav>
  );
}
