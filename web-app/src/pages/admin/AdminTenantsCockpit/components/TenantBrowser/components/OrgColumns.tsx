import {
  ClockCounterClockwiseIcon,
  DatabaseIcon,
  FileTextIcon,
  FolderOpenIcon,
  GearSixIcon,
  type Icon,
  ShieldCheckIcon,
  SquaresFourIcon,
  StackIcon,
  UsersIcon
} from "@phosphor-icons/react";
import type { ReactNode } from "react";
import { useAdminOrgDetail } from "@/hooks/api/adminTenants/useAdminOrgs";
import { AdminToneTag } from "@/pages/admin/components/AdminToneTag";
import type { AdminOrgDetail } from "@/services/api/adminTenants";
import { ColumnPane } from "../../../../AdminCustomApps/components/AppBrowser/ColumnPane";
import type { SelectHow } from "../../../../AdminCustomApps/components/AppBrowser/useColumnKeys";
import {
  ALL_ITEMS,
  type ItemPage,
  ORG_PAGES,
  type OrgPageId,
  type TenantSelection,
  tenantHref,
  workspaceProblem
} from "../../../tenantBrowserModel";
import { TENANTS_TESTID } from "./EntityColumns";

const PAGE_ICON: Record<OrgPageId, Icon> = {
  overview: SquaresFourIcon,
  members: UsersIcon,
  roles: ShieldCheckIcon,
  workspaces: FolderOpenIcon,
  activity: ClockCounterClockwiseIcon,
  compiles: FileTextIcon,
  oltp: DatabaseIcon,
  settings: GearSixIcon
};

const keep = (s: TenantSelection) => ({ query: s.query, filter: s.filter, partner: s.partner });

/**
 * The second tier: the selected org's pages, which were sections of one scrolling page.
 *
 * Members and Workspaces say how many there are — and Workspaces, when one has failed,
 * says that instead, toned, because a failed workspace is the thing an operator opens
 * this org for. The other pages carry no count: what Activity or Compiles would count is
 * not known until the page loads, and a guess is worse than nothing.
 */
export const OrgPagesColumn = ({
  selection,
  onSelect,
  onLeaveColumn
}: {
  selection: TenantSelection;
  onSelect: (page: OrgPageId, how: SelectHow) => void;
  onLeaveColumn: (delta: -1 | 1) => void;
}) => {
  const orgId = selection.id ?? "";
  const { data: detail } = useAdminOrgDetail(orgId);
  return (
    <ColumnPane
      id='pages'
      label='Pages'
      depth={1}
      width='w-40'
      testIdPrefix={TENANTS_TESTID}
      selectedId={selection.page}
      empty='No pages.'
      // Every row is built from `ORG_PAGES`, so the id coming back is one of theirs.
      onSelect={(id, how) => onSelect(id as OrgPageId, how)}
      onLeaveColumn={onLeaveColumn}
      rows={ORG_PAGES.map((p) => {
        const PageIcon = PAGE_ICON[p.id];
        return {
          id: p.id,
          label: p.label,
          href: tenantHref({ type: "orgs", id: orgId, page: p.id, ...keep(selection) }),
          children: (
            <>
              <PageIcon className='size-3.5 shrink-0' aria-hidden />
              <span className='min-w-0 flex-1 truncate'>{p.label}</span>
              <PageSignal page={p.id} detail={detail} />
            </>
          )
        };
      })}
    />
  );
};

const PageSignal = ({ page, detail }: { page: OrgPageId; detail: AdminOrgDetail | undefined }) => {
  if (!detail) return null;
  if (page === "members")
    return (
      <span className='shrink-0 tabular-nums text-subtle-foreground'>{detail.owners.length}</span>
    );
  if (page !== "workspaces") return null;
  const failed = detail.workspaces.filter((w) => w.status === "failed").length;
  if (failed > 0)
    return (
      <AdminToneTag
        problem={{ label: `${failed} failed`, tone: "danger" }}
        data-testid={`${TENANTS_TESTID}-pages-workspaces-failed`}
      />
    );
  return (
    <span className='shrink-0 tabular-nums text-subtle-foreground'>{detail.workspaces.length}</span>
  );
};

/**
 * The third tier, under Members or Workspaces: the org's members or its workspaces,
 * after a first row that stands for the whole list (the OLTP browser's Database row).
 *
 * This is what lets an operator go from an org to one of its workspaces without leaving
 * the org: before, a workspace opened on a page of its own and the org was a link back.
 */
export const OrgItemsColumn = ({
  page,
  selection,
  onSelect,
  onLeaveColumn
}: {
  page: ItemPage;
  selection: TenantSelection;
  onSelect: (item: string, how: SelectHow) => void;
  onLeaveColumn: (delta: -1 | 1) => void;
}) => {
  const orgId = selection.id ?? "";
  const { data: detail } = useAdminOrgDetail(orgId);
  const href = (item: string | null) =>
    tenantHref({ type: "orgs", id: orgId, page, item, ...keep(selection) });
  const isMembers = page === "members";
  const items = isMembers ? memberRows(detail) : workspaceRows(detail);

  return (
    <ColumnPane
      id={page}
      label={isMembers ? "Members" : "Workspaces"}
      depth={2}
      width='w-56 2xl:w-64'
      testIdPrefix={TENANTS_TESTID}
      selectedId={selection.item ?? ALL_ITEMS}
      empty={detail ? "None yet." : "Loading…"}
      onSelect={onSelect}
      onLeaveColumn={onLeaveColumn}
      rows={[
        {
          id: ALL_ITEMS,
          label: isMembers ? "All members" : "All workspaces",
          href: href(null),
          children: (
            <>
              <StackIcon className='size-3.5 shrink-0' aria-hidden />
              <span className='min-w-0 flex-1 truncate'>
                {isMembers ? "All members" : "All workspaces"}
              </span>
              <span className='shrink-0 tabular-nums text-subtle-foreground'>{items.length}</span>
            </>
          )
        },
        ...items.map((row) => ({
          id: row.id,
          label: row.label,
          href: href(row.id),
          children: (
            <>
              {/* An empty glyph slot keeps names aligned under the list's own row. */}
              <span className='size-3.5 shrink-0' aria-hidden />
              <span className='min-w-0 flex-1 truncate' title={row.title}>
                {row.label}
              </span>
              {row.trailing}
            </>
          )
        }))
      ]}
    />
  );
};

interface ItemRow {
  id: string;
  label: string;
  title: string;
  trailing: ReactNode;
}

function memberRows(detail: AdminOrgDetail | undefined): ItemRow[] {
  return (detail?.owners ?? []).map((m) => ({
    id: m.user_id,
    label: m.name || m.email,
    title: m.email,
    // A role is not a status, so it is not toned: a quiet word, like a schema's eye.
    trailing: <span className='shrink-0 text-subtle-foreground'>{m.role}</span>
  }));
}

function workspaceRows(detail: AdminOrgDetail | undefined): ItemRow[] {
  return (detail?.workspaces ?? []).map((w) => {
    const problem = workspaceProblem(w.status);
    return {
      id: w.id,
      label: w.name,
      title: w.name,
      trailing: problem ? (
        <AdminToneTag problem={problem} title={`${w.name}: ${problem.label}`} />
      ) : w.status === "not_oxy_project" ? (
        <span className='shrink-0 text-subtle-foreground'>not oxy</span>
      ) : null
    };
  });
}
