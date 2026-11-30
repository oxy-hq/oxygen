import { AppWindowIcon, BuildingsIcon, ScrollIcon, UserGearIcon } from "@phosphor-icons/react";
import type { ComponentType } from "react";
import { useLocation, useNavigate } from "react-router-dom";
import OxyLogo from "@/components/OxyLogo";
import type { RailItem } from "@/components/Shell/RailItem";
import { ShellNavSheet } from "@/components/Shell/ShellNavSheet";
import { ToggleRail } from "@/components/Shell/ToggleRail";
import { iconControl } from "@/components/ui/reference/tokens";
import ROUTES from "@/libs/utils/routes";
import { usePartnerConsole } from "../../context";

type NavItem = {
  to: string;
  label: string;
  icon: ComponentType<{ className?: string }>;
  /** Rendered only when this person can actually use it. */
  visible: (v: ReturnType<typeof usePartnerConsole>["active"]) => boolean;
};

/**
 * Same shape as the admin console's rail, because it is the same *kind* of surface: an
 * operations console for someone administering other people's organizations. The
 * only difference is reach.
 *
 * One flat, four-item list — Clients and Custom apps are the two nouns a partner
 * works in; Team and Activity are the supporting surfaces. Workspace health used
 * to be its own item, but it's inherently per-client, so it now lives inside each
 * client's detail. Items are capability-driven — an item nobody can use is not
 * rendered rather than rendered and then 403'd. (The server re-checks regardless.)
 */
const NAV: NavItem[] = [
  {
    to: ROUTES.PARTNERS.ROOT,
    label: "Clients",
    icon: BuildingsIcon,
    visible: () => true
  },
  {
    to: ROUTES.PARTNERS.APPS,
    label: "Custom apps",
    icon: AppWindowIcon,
    visible: (p) => p.capabilities.manage_apps
  },
  {
    to: ROUTES.PARTNERS.TEAM,
    label: "Team",
    icon: UserGearIcon,
    // Visible to every operator. Granting access is the org owner/admin's job — the
    // server 403s a plain member's toggle — but the roster itself is fine to show.
    visible: () => true
  },
  {
    to: ROUTES.PARTNERS.ACTIVITY,
    label: "Activity",
    icon: ScrollIcon,
    visible: (p) => p.capabilities.view_audit
  }
];

/** The console's entries as the product rail draws them, under the partner's name. */
function usePartnerRail(): { groups: RailItem[][]; groupTitles: string[] } {
  const location = useLocation();
  const navigate = useNavigate();
  const { active } = usePartnerConsole();
  const items = NAV.filter((i) => i.visible(active)).map(
    ({ to, label, icon: Icon }): RailItem => ({
      key: to,
      label,
      testId: `partner-rail-${to.replace(/^\/partners\/?/, "") || "clients"}`,
      icon: <Icon className={iconControl} />,
      // ROOT is a prefix of every other partner route, so it only counts as active on an
      // exact match.
      active:
        to === ROUTES.PARTNERS.ROOT ? location.pathname === to : location.pathname.startsWith(to),
      // A real link, so an entry still opens in a new tab; a plain click stays in the SPA.
      href: to,
      onSelect: () => {
        void navigate(to);
      }
    })
  );
  return { groups: [items], groupTitles: [active.name] };
}

/** The console's mark at the rail's head: Oxygen's, 20px in the head's 28px cell. */
function PartnerMark() {
  return (
    <span className='flex size-7 items-center justify-center [&>img]:size-5'>
      <OxyLogo />
    </span>
  );
}

/**
 * The partner console's rail: the product rail (`components/Shell/ToggleRail`), as the
 * admin console's is, so the home and both consoles are drawn as one product. Oxygen's
 * mark and "Partner" at the head (the mark turns into the open / close toggle), the
 * partner's name over its entries while open; closed, a strip of marks named in hints.
 */
export function PartnerSidebar({ open, onToggle }: { open: boolean; onToggle: () => void }) {
  const { groups, groupTitles } = usePartnerRail();
  return (
    <ToggleRail
      open={open}
      onToggle={onToggle}
      logo={<PartnerMark />}
      name='Partner'
      groups={groups}
      groupTitles={groupTitles}
    />
  );
}

/** The rail's phone form, for the top bar below `md`: the same entries in the drawer. */
export function PartnerNavSheet() {
  const { groups, groupTitles } = usePartnerRail();
  return (
    <ShellNavSheet
      title='Partner'
      top={<PartnerMark />}
      groups={groups}
      groupTitles={groupTitles}
    />
  );
}
