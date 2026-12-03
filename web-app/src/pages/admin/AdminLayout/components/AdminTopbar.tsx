import { HouseIcon } from "@phosphor-icons/react";
import { useLayoutEffect, useRef } from "react";
import { Link, useLocation } from "react-router-dom";
import {
  Breadcrumb,
  BreadcrumbItem,
  BreadcrumbLink,
  BreadcrumbList,
  BreadcrumbPage,
  BreadcrumbSeparator
} from "@/components/ui/shadcn/breadcrumb";
import { Button } from "@/components/ui/shadcn/button";
import { Separator } from "@/components/ui/shadcn/separator";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/shadcn/tooltip";
import ROUTES from "@/libs/utils/routes";
import { AdminEntitySearch } from "../../components/AdminEntitySearch";
import { ADMIN_NAV_GROUPS, type AdminNavGroup } from "../adminNav";
import { AdminIdentity } from "./AdminIdentity";
import { AdminNavSheet } from "./AdminSidebar";
import { SystemStatus } from "./SystemStatus";

/**
 * The top bar's width below which a page's bar (`AdminPageBar`) never moves into it: it
 * stays the row under the top bar it always was. Above it the bar moves in if it fits,
 * measured (see `check` below), since each page's bar is a different width.
 */
export const PAGE_BAR_MIN_WIDTH = 640;

/** The room a page's summary line keeps in the top bar: a status ("3 need attention")
 *  squeezed to an ellipsis is a status nobody can read, so a bar that would do that
 *  stays in its own row instead. */
const SUMMARY_MIN_WIDTH = 160;

interface AdminTopbarProps {
  title: string;
  /** The rail group this page sits under, or null for a page outside the rail. */
  group: AdminNavGroup | null;
  /**
   * Hands the layout the element a page's bar should render into, or `null` while the
   * bar is too narrow to hold one. Must be stable (a state setter).
   */
  onPageBarTarget?: (target: HTMLElement | null) => void;
}

/**
 * Global admin header, drawn as the home's top bar (`Shell/TopBar`): 48px on the rail's
 * ground, so the rail's head ("Admin" and its toggle) sits level with the breadcrumb, as
 * the org's name does on the home. Left: the nav sheet below `md` (the rail toggles from
 * its own head), a back-to-home button (the only "exit admin" affordance), and the
 * breadcrumb. Middle: the page's own bar, when it has one and there is room
 * (`AdminPageBar`). Right: the deployment (mode, UTC clock, build), entity search, and the
 * operator's platform role (see AdminIdentity).
 *
 * **It must fit in one row at any width**, so it sheds by its own width (`@container`),
 * not the viewport's: with the rail open the bar is 14rem narrower than the window. A
 * page's bar goes first (back to its own row when it does not fit), then the clock below
 * 72rem, the mode below 64rem, the build below 48rem, and Search's label and
 * the role below 28rem. The page title truncates rather than wraps.
 */
export function AdminTopbar({ title, group, onPageBarTarget }: AdminTopbarProps) {
  const headerRef = useRef<HTMLElement>(null);
  const slotRef = useRef<HTMLDivElement>(null);
  // How wide the top bar must be to hold this page's bar. Starts at the floor; a bar that
  // turns out wider than its room raises it by what it lacked.
  const need = useRef(PAGE_BAR_MIN_WIDTH);
  const replace = useRef<() => void>(() => {});
  const { pathname } = useLocation();

  useLayoutEffect(() => {
    const header = headerRef.current;
    const slot = slotRef.current;
    if (!header || !slot || !onPageBarTarget) return;
    let inside = false;
    const place = () => {
      const fits = header.clientWidth >= need.current;
      if (fits !== inside) {
        inside = fits;
        onPageBarTarget(fits ? slot : null);
      }
    };
    // A bar wider than the room it got (or one that leaves its summary no room to be
    // read) goes back to its own row, and stays there until the top bar has grown by
    // what it lacked: its controls never shrink, so it would otherwise run under the
    // console's own controls (Compiles' did, with the rail open).
    const check = () => {
      const summary = slot.querySelector<HTMLElement>("[data-admin-page-bar-summary]");
      const cramped = summary?.textContent?.trim() ? SUMMARY_MIN_WIDTH - summary.clientWidth : 0;
      const over = Math.max(slot.scrollWidth - slot.clientWidth, cramped);
      if (inside && over > 1) need.current = header.clientWidth + over;
      place();
    };
    replace.current = place;
    place();
    if (typeof ResizeObserver === "undefined") return () => onPageBarTarget(null);
    const resize = new ResizeObserver(check);
    resize.observe(header);
    const content = new MutationObserver(check);
    content.observe(slot, { childList: true, subtree: true, characterData: true });
    return () => {
      resize.disconnect();
      content.disconnect();
      replace.current = () => {};
      onPageBarTarget(null);
    };
  }, [onPageBarTarget]);

  // Another page, another bar: give it the floor again rather than the last one's need.
  // biome-ignore lint/correctness/useExhaustiveDependencies: navigation is the trigger, not an input
  useLayoutEffect(() => {
    need.current = PAGE_BAR_MIN_WIDTH;
    replace.current();
  }, [pathname]);

  return (
    <header
      ref={headerRef}
      className='@container flex h-12 shrink-0 items-center gap-1 border-border-subtle border-b bg-sidebar px-2'
    >
      {/* The rail opens from its own head; below `md`, where the rail gives way, the
          nav sheet is the way in. */}
      <div className='flex md:hidden'>
        <AdminNavSheet />
      </div>
      <Tooltip>
        <TooltipTrigger asChild>
          <Button asChild variant='ghost' size='icon' className='size-7 text-muted-foreground'>
            <Link to={ROUTES.ROOT} aria-label='Back to home'>
              <HouseIcon className='size-4' />
            </Link>
          </Button>
        </TooltipTrigger>
        <TooltipContent side='bottom'>Back to home</TooltipContent>
      </Tooltip>
      <Separator orientation='vertical' className='mx-1 h-4' />
      <Breadcrumb className='min-w-0'>
        <BreadcrumbList className='flex-nowrap gap-1 whitespace-nowrap sm:gap-1'>
          {/* The console's home (`/admin`, the "does anything need me?" rollup). The rail's
              head is its open / close toggle, so this is the way back to it. */}
          <BreadcrumbItem className='text-muted-foreground text-xs'>
            <BreadcrumbLink asChild>
              <Link to={ROUTES.ADMIN.ROOT} data-testid='admin-breadcrumb-home'>
                Admin
              </Link>
            </BreadcrumbLink>
          </BreadcrumbItem>
          <BreadcrumbSeparator />
          {/* The group, so the breadcrumb states the whole position. The pages used to
              print it themselves as an eyebrow — a third copy of the title line, in a
              third wording. */}
          {group ? (
            <>
              <BreadcrumbItem className='@4xl:block hidden text-muted-foreground text-xs'>
                {ADMIN_NAV_GROUPS[group]}
              </BreadcrumbItem>
              <BreadcrumbSeparator className='@4xl:block hidden' />
            </>
          ) : null}
          <BreadcrumbItem className='min-w-0'>
            <BreadcrumbPage className='truncate font-medium text-xs'>{title}</BreadcrumbPage>
          </BreadcrumbItem>
        </BreadcrumbList>
      </Breadcrumb>
      {/* A page's bar renders in here (`AdminPageBar`). Empty, it still takes the middle,
          which keeps the console's controls on the right. */}
      <div
        ref={slotRef}
        className='ml-2 flex min-w-0 flex-1 items-center'
        data-testid='admin-topbar-page-bar'
      />
      <div className='ml-2 flex shrink-0 items-center gap-2'>
        <SystemStatus />
        <AdminEntitySearch />
        {/* Who is wielding this surface, and with what authority. Cross-tenant
            power should never be anonymous. */}
        <AdminIdentity />
      </div>
    </header>
  );
}
