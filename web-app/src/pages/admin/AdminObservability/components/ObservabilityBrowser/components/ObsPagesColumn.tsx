import { CoinsIcon, CpuIcon, GaugeIcon } from "@phosphor-icons/react";
import { ColumnPane } from "@/pages/admin/AdminCustomApps/components/AppBrowser/ColumnPane";
import type { SelectHow } from "@/pages/admin/AdminCustomApps/components/AppBrowser/useColumnKeys";
import {
  OBS_PAGES,
  type ObsPageId,
  type ObsView,
  obsHref
} from "../../../observabilityBrowserModel";
import { OBS_BROWSER } from "./ObsOrgsColumn";

const ICONS: Record<ObsPageId, typeof CoinsIcon> = {
  cost: CoinsIcon,
  resources: CpuIcon,
  apps: GaugeIcon
};

/**
 * The second tier: the selected org's console pages. Three fixed one-word rows, so like
 * the custom-app browser's Pages tier it does not grow at `2xl`.
 */
export const ObsPagesColumn = ({
  orgId,
  page,
  view,
  onSelect,
  onLeaveColumn
}: {
  orgId: string;
  page: ObsPageId | null;
  view: ObsView;
  onSelect: (id: ObsPageId, how: SelectHow) => void;
  onLeaveColumn: (delta: -1 | 1) => void;
}) => (
  <ColumnPane
    id='pages'
    label='Pages'
    depth={1}
    width='w-40'
    testIdPrefix={OBS_BROWSER}
    selectedId={page}
    empty='This console has no pages.'
    // Every row is built from `OBS_PAGES`, so the id coming back is one of theirs.
    onSelect={(id, how) => onSelect(id as ObsPageId, how)}
    onLeaveColumn={onLeaveColumn}
    rows={OBS_PAGES.map((p) => {
      const Icon = ICONS[p.id];
      return {
        id: p.id,
        label: p.label,
        href: obsHref(orgId, p.id, view),
        children: (
          <>
            <Icon className='size-3.5 shrink-0' aria-hidden />
            <span className='min-w-0 flex-1 truncate'>{p.label}</span>
          </>
        )
      };
    })}
  />
);
