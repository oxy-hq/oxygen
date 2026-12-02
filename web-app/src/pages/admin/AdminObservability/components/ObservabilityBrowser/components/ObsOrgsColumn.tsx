import { StackIcon } from "@phosphor-icons/react";
import { ColumnPane } from "@/pages/admin/AdminCustomApps/components/AppBrowser/ColumnPane";
import type { SelectHow } from "@/pages/admin/AdminCustomApps/components/AppBrowser/useColumnKeys";
import { AdminToneTag } from "@/pages/admin/components/AdminToneTag";
import type { FleetSummary } from "../../../fleetSummary";
import { money } from "../../../format";
import {
  type ObsPageId,
  type ObsView,
  type OrgColumnRow,
  obsHref,
  orgColumnRows
} from "../../../observabilityBrowserModel";

/** The row that stands for the whole fleet. */
export const ALL_ORGS = "__all__";

export const OBS_BROWSER = "admin-observability-browser";

/**
 * The first tier: `All organizations`, then every org — the ones that cost something, most
 * expensive first, then the idle ones under their own heading (`orgColumnRows`).
 *
 * A row's href keeps the page you are on, so a ⌘-click opens the same page of another org.
 */
export const ObsOrgsColumn = ({
  summary,
  view,
  page,
  selectedId,
  onSelect,
  onLeaveColumn
}: {
  summary: FleetSummary;
  view: ObsView;
  page: ObsPageId | null;
  selectedId: string;
  onSelect: (id: string, how: SelectHow) => void;
  onLeaveColumn: (delta: -1 | 1) => void;
}) => (
  <ColumnPane
    id='orgs'
    label='Organizations'
    depth={0}
    width='w-56 2xl:w-64'
    testIdPrefix={OBS_BROWSER}
    selectedId={selectedId}
    empty={view.query ? "No organization matches that filter." : "No organizations yet."}
    onSelect={onSelect}
    onLeaveColumn={onLeaveColumn}
    rows={[
      {
        id: ALL_ORGS,
        label: "All organizations",
        href: obsHref(null, null, view),
        children: (
          <>
            <StackIcon className='size-3.5 shrink-0' aria-hidden />
            <span className='min-w-0 flex-1 truncate'>All organizations</span>
            <span
              className='shrink-0 tabular-nums text-subtle-foreground'
              title='Cost to serve, every org'
            >
              {money(summary.total)}
            </span>
          </>
        )
      },
      ...orgColumnRows(summary, view.query).map((item) => ({
        id: item.row.org_id,
        label: item.row.org_name,
        href: obsHref(item.row.org_id, page, view),
        group: item.group,
        children: <OrgRowBody item={item} />
      }))
    ]}
  />
);

const OrgRowBody = ({ item }: { item: OrgColumnRow }) => {
  const { row, trailing } = item;
  return (
    <>
      {/* An empty glyph slot keeps names aligned with `All organizations`, whose icon is
          then the one thing here that means something: this row is not an org. */}
      <span className='size-3.5 shrink-0' aria-hidden />
      <span className='min-w-0 flex-1 truncate' title={row.org_name}>
        {row.org_name}
      </span>
      {trailing.problem ? (
        <AdminToneTag
          problem={trailing.problem}
          title={`${row.org_name}: cost to serve more than doubled`}
          data-testid={`${OBS_BROWSER}-jump-${row.org_id}`}
        />
      ) : trailing.text ? (
        <span className='shrink-0 tabular-nums text-subtle-foreground'>{trailing.text}</span>
      ) : null}
    </>
  );
};
