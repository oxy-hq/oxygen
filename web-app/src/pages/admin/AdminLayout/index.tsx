import { useEffect, useState } from "react";
import { Navigate, Outlet, useLocation } from "react-router-dom";
import { Spinner } from "@/components/ui/shadcn/spinner";
import { useActingSession } from "@/hooks/api/adminAssume/useActingSession";
import useCurrentUser from "@/hooks/api/users/useCurrentUser";
import { AdminHeadingProvider } from "../components/AdminHeading";
import { AdminPageBarTargetProvider } from "../components/AdminPageBar";
import {
  adminPageGroup,
  adminPageTitle,
  canReachAdminRoute,
  firstReachableAdminRoute
} from "./adminNav";
import { AdminSidebar } from "./components/AdminSidebar";
import { AdminTopbar } from "./components/AdminTopbar";
import { useAdminRailOpen, useRailShortcut } from "./sidebarPreference";

export default function AdminLayout() {
  const location = useLocation();
  const { data: user, isPending } = useCurrentUser();
  const title = adminPageTitle(location.pathname, location.search);
  const group = adminPageGroup(location.pathname, location.search);

  // The browser tab says which admin page it is. Every tab used to read "Oxygen", so
  // five console tabs were five identical labels. Put back on the way out, so the
  // product does not keep an admin page's name after the console is left.
  useEffect(() => {
    const before = document.title;
    document.title = `${title} · Admin`;
    return () => {
      document.title = before;
    };
  }, [title]);

  const acting = useActingSession();
  // Above the early returns below, as every hook must be.
  const [railOpen, setRailOpen] = useAdminRailOpen();
  useRailShortcut(railOpen, setRailOpen);
  // Where a page's bar renders: the top bar's slot while it has room, else in the page.
  const [pageBarTarget, setPageBarTarget] = useState<HTMLElement | null>(null);

  if (isPending) {
    return (
      <div className='flex h-full w-full items-center justify-center'>
        <Spinner className='size-6' />
      </div>
    );
  }

  const isOwner = user?.is_owner ?? false;
  const isAppAdmin = user?.is_app_admin ?? false;
  const capabilities = user?.platform_capabilities ?? [];

  // No admin role at all — go home. Avoids a "Failed to load" stuck state
  // for users who land on `/admin/apps` via a stale bookmark.
  if (!isOwner && !isAppAdmin) {
    return <Navigate to='/' replace />;
  }

  // Staff member on a route their standing does not reach — bounce to the first surface
  // their standing DOES reach, rather than paint a page of 403s.
  //
  // Asks the SAME map the sidebar filters on. This used to be a separate hardcoded list
  // of path prefixes, written when "not owner" meant "app admin" and there were no
  // capabilities; every capability added to a nav item afterwards made that item appear
  // and then bounce. `Staff access` is the one that caught it — visible in the rail,
  // redirecting on click, for every Global Admin.
  if (!canReachAdminRoute(location.pathname, { isOwner, capabilities })) {
    // Not a fixed route: Custom apps is itself gated on `manage_apps`, so a future
    // preset without it would be redirected to a page the guard bounces it off again.
    return <Navigate to={firstReachableAdminRoute({ isOwner, capabilities })} replace />;
  }

  // You cannot be in here while acting as a tenant. The server already refuses
  // the whole staff surface (assume::block_admin_while_acting), so rendering the
  // admin shell would just paint a page of 403s — but the deeper reason is that
  // "acting as" only means something if it changes where you are and what you can
  // do. Sitting in the admin panel with a banner on top changed neither.
  //
  // The banner's Stop button ends the session and brings you straight back.
  if (acting.isActing && acting.landing) {
    return <Navigate to={acting.landing} replace />;
  }

  // The product's rail (`components/Shell/ToggleRail`), as the home draws it: it sits in
  // this row's flow, so opening it narrows the page beside it rather than covering it.
  // Below `md` the top bar's nav sheet stands in for it. Its open state is the console's
  // own key (`sidebarPreference`).
  return (
    <div className='flex h-full w-full min-w-0 bg-background'>
      <div className='hidden h-full md:flex'>
        <AdminSidebar open={railOpen} onToggle={() => setRailOpen(!railOpen)} />
      </div>
      {/* `min-w-0` because this is a flex item in the rail's row, so without it its
          minimum width is its widest page's content. The custom-apps fleet's table
          floored it at 705px: below that the pane ran past the viewport and the
          header's right-hand actions ("New app") were clipped off-screen, unreachable.
          With it, wide content scrolls inside the page's own `overflow-auto`. */}
      <div className='flex h-full min-w-0 flex-1 flex-col'>
        <AdminTopbar title={title} group={group} onPageBarTarget={setPageBarTarget} />
        {/* The page's landmark (shadcn's SidebarInset used to be the `<main>`): a screen
            reader's "main" lands on the page, not the rail or the top bar. Pages draw no
            `<main>` of their own, since a second one would nest. */}
        <main className='min-h-0 flex-1 overflow-auto'>
          {/* One `<h1>` per page: the page's own, or, for a page that draws none (the
              column browsers), a visually hidden one named from the route map. */}
          <AdminPageBarTargetProvider value={pageBarTarget}>
            <AdminHeadingProvider fallback={title}>
              <Outlet />
            </AdminHeadingProvider>
          </AdminPageBarTargetProvider>
        </main>
      </div>
    </div>
  );
}
