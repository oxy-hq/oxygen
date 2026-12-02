import {
  BroadcastIcon,
  CubeIcon,
  DatabaseIcon,
  FlaskIcon,
  FolderIcon,
  GlobeIcon,
  NetworkIcon,
  PulseIcon,
  ScalesIcon
} from "@phosphor-icons/react";
import type React from "react";
import { useLocation, useNavigate } from "react-router-dom";
import { ThemeToggle } from "@/components/ThemeToggle";
import { focusRing, sectionLinkOff, sectionLinkOn } from "@/components/ui/reference/tokens";
import { Button } from "@/components/ui/shadcn/button";
import { useAuth } from "@/contexts/AuthContext";
import { cn } from "@/libs/shadcn/utils";
import ROUTES from "@/libs/utils/routes";
import useCurrentOrg from "@/stores/useCurrentOrg";

enum SidebarViewMode {
  WORLD_MODEL = "world-model",
  FILES = "files",
  DATABASE = "database",
  COORDINATOR = "coordinator",
  OBSERVABILITY = "observability",
  SEMANTIC = "semantic",
  EXPERIMENTS = "experiments",
  DECISIONS = "decisions",
  EDGE = "edge"
}

type IdeRoutes = ReturnType<ReturnType<typeof ROUTES.ORG>["WORKSPACE"]>["IDE"];

interface NavItem {
  mode: SidebarViewMode;
  label: string;
  icon: React.ComponentType<{ className?: string }>;
  testId?: string;
  enterpriseOnly?: boolean;
  /** Where the button goes. */
  to: (ide: IdeRoutes) => string;
  /** The paths it lights up on. */
  matches: (pathname: string) => boolean;
}

const under =
  (...segments: string[]) =>
  (pathname: string) =>
    segments.some((s) => pathname.includes(`/ide/${s}`));

/** The rail, top to bottom. */
const NAV: NavItem[] = [
  {
    mode: SidebarViewMode.WORLD_MODEL,
    label: "World Model",
    icon: GlobeIcon,
    testId: "ide-nav-world-model",
    to: (ide) => ide.WORLD_MODEL.ROOT,
    matches: under("world-model")
  },
  {
    mode: SidebarViewMode.FILES,
    label: "Files (read-only)",
    icon: FolderIcon,
    testId: "ide-nav-files",
    to: (ide) => ide.FILES.ROOT,
    matches: under("files")
  },
  {
    mode: SidebarViewMode.DATABASE,
    label: "SQL client",
    icon: DatabaseIcon,
    testId: "ide-nav-database",
    to: (ide) => ide.DATABASE.ROOT,
    matches: under("database")
  },
  {
    mode: SidebarViewMode.COORDINATOR,
    label: "Coordinator",
    icon: BroadcastIcon,
    to: (ide) => ide.COORDINATOR.OVERVIEW,
    matches: under("coordinator")
  },
  {
    mode: SidebarViewMode.OBSERVABILITY,
    label: "Observability",
    icon: PulseIcon,
    enterpriseOnly: true,
    to: (ide) => ide.OBSERVABILITY.TRACES,
    matches: under("observability")
  },
  {
    mode: SidebarViewMode.SEMANTIC,
    label: "Semantic Model",
    icon: NetworkIcon,
    testId: "ide-nav-semantic",
    to: (ide) => ide.SEMANTIC.ROOT,
    matches: under("semantic")
  },
  {
    mode: SidebarViewMode.EXPERIMENTS,
    label: "Experiments",
    icon: FlaskIcon,
    testId: "ide-nav-experiments",
    to: (ide) => ide.EXPERIMENTS.ROOT,
    matches: under("experiments")
  },
  {
    mode: SidebarViewMode.DECISIONS,
    label: "Decisions",
    icon: ScalesIcon,
    testId: "ide-nav-decisions",
    to: (ide) => ide.DECISIONS.ROOT,
    matches: under("decisions")
  },
  {
    mode: SidebarViewMode.EDGE,
    label: "Edge",
    icon: CubeIcon,
    to: (ide) => ide.EDGE.ROOT,
    // /ide/compliance is a legacy alias that still routes through the Edge
    // shell (see App.tsx redirect), so highlight the Edge button for it too.
    matches: under("edge", "compliance")
  }
];

/** The order a path is matched in: experiments and decisions first, as they were. */
const MATCH_ORDER = [
  SidebarViewMode.EXPERIMENTS,
  SidebarViewMode.DECISIONS,
  SidebarViewMode.WORLD_MODEL,
  SidebarViewMode.FILES,
  SidebarViewMode.DATABASE,
  SidebarViewMode.COORDINATOR,
  SidebarViewMode.OBSERVABILITY,
  SidebarViewMode.SEMANTIC,
  SidebarViewMode.EDGE
];

/** The section `pathname` is in; anything else (the IDE's root among it) is Files. */
const getViewModeFromPath = (pathname: string): SidebarViewMode => {
  const hit = MATCH_ORDER.find((mode) => NAV.find((n) => n.mode === mode)?.matches(pathname));
  return hit ?? SidebarViewMode.FILES;
};

const Sidebar: React.FC = () => {
  const navigate = useNavigate();
  const location = useLocation();
  const { authConfig } = useAuth();
  const orgSlug = useCurrentOrg((s) => s.org?.slug) ?? "";

  const ide = ROUTES.ORG(orgSlug).WORKSPACE().IDE;
  const currentViewMode = getViewModeFromPath(location.pathname);
  const items = NAV.filter((n) => !n.enterpriseOnly || authConfig.enterprise);

  return (
    <div className='flex h-full flex-col border-border-subtle border-r bg-sidebar-background'>
      <div className='flex flex-col items-center gap-1 px-1 py-2'>
        {items.map(({ mode, label, icon: Icon, testId, to }) => (
          <Button
            key={mode}
            variant='ghost'
            size='icon'
            onClick={() => navigate(to(ide))}
            data-testid={testId}
            tooltip={{ content: label, side: "right" }}
            className={cn(
              "h-8 w-8",
              focusRing,
              currentViewMode === mode ? sectionLinkOn : sectionLinkOff
            )}
          >
            <Icon className='h-4 w-4' />
          </Button>
        ))}
      </div>
      <div className='mt-auto flex flex-col items-center px-1 py-2'>
        <ThemeToggle
          align='start'
          side='right'
          className='text-subtle-foreground hover:bg-row-hover hover:text-foreground'
        />
      </div>
    </div>
  );
};

export default Sidebar;
