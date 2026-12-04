import { ArrowsClockwiseIcon, FolderOpenIcon } from "@phosphor-icons/react";
import { useMemo, useState } from "react";
import { useNavigate } from "react-router-dom";
import { type FactoryTarget, OpenFactoryDialog } from "@/components/admin/OpenFactoryDialog";
import { OxygenFactoryMark } from "@/components/OxygenFactoryMark";
import { Button } from "@/components/ui/shadcn/button";
import { Card, CardContent, CardHeader } from "@/components/ui/shadcn/card";
import { Table, TableBody, TableCell, TableHeader, TableRow } from "@/components/ui/shadcn/table";
import { useAllAdminOrgs } from "@/hooks/api/adminTenants/useAdminOrgs";
import { useAdminWorkspacePages } from "@/hooks/api/adminTenants/useAdminWorkspaces";
import ROUTES from "@/libs/utils/routes";
import { CopyableId } from "@/pages/admin/components/CopyableId";
import type { WorkspaceStatusId } from "@/services/api/adminTenants";
import { AdminAsync } from "../components/AdminAsync";
import { AdminEmptyState } from "../components/AdminEmptyState";
import { AdminLoadMore } from "../components/AdminLoadMore";
import { AdminPage } from "../components/AdminPage";
import { AdminStatusPill, type AdminStatusTone } from "../components/AdminStatusPill";
import { ADMIN_HEADER_ROW_CLASS, ADMIN_ROW_CLASS, AdminTh } from "../components/AdminTable";
import { useAdminListParams } from "../components/useAdminListParams";
import { countOf } from "../utils";
import { WORKSPACE_FILTER_KEYS, WorkspaceFilters } from "./components/WorkspaceFilters";

const STATUS_PILL: Record<WorkspaceStatusId, { tone: AdminStatusTone; label: string }> = {
  ready: { tone: "ok", label: "Ready" },
  cloning: { tone: "info", label: "Cloning" },
  failed: { tone: "danger", label: "Failed" },
  not_oxy_project: { tone: "muted", label: "Not Oxy" }
};

/**
 * `/admin/workspaces` — OXY_OWNER-only directory of every workspace
 * across every organization.
 */
export default function AdminWorkspaces() {
  const navigate = useNavigate();
  // Filters live in the URL (`?search=&status=`), so a filtered list can be linked and the
  // console home's "failed to provision" finding opens it already narrowed.
  const [filters, setFilter] = useAdminListParams(WORKSPACE_FILTER_KEYS);
  const search = filters.search ?? "";
  // "Open Factory…" from the header (pick any workspace), or a row's own action.
  const [openFactory, setOpenFactory] = useState<{ target: FactoryTarget | null } | null>(null);
  // The row has only the org's slug; the consent text names the org, so look its
  // name up the way the picker does.
  const orgPages = useAllAdminOrgs();
  const orgNames = useMemo(
    () => new Map((orgPages.data?.pages.flat() ?? []).map((o) => [o.id, o.name] as const)),
    [orgPages.data]
  );

  // The whole query, not `data: workspaces = []`: that default rendered a failed fetch
  // as "No workspaces yet.", so an outage and an empty deployment looked the same.
  const workspaces = useAdminWorkspacePages({
    search: search || undefined,
    status: filters.status as WorkspaceStatusId | undefined
  });
  const { isLoading, isFetching, refetch } = workspaces;

  return (
    <AdminPage
      width='wide'
      description='Every workspace across every organization. Search, filter by status, and operate on the membership.'
      data-testid='admin-workspaces'
    >
      <Card>
        {/* Wraps on a narrow window: the search takes the row, the filter and actions go
            below it, instead of the row holding its width and pushing the card off-screen. */}
        <CardHeader className='flex-row flex-wrap items-center justify-between gap-2 space-y-0 border-b py-4'>
          <WorkspaceFilters filters={filters} setFilter={setFilter} />

          <div className='flex flex-wrap items-center gap-3'>
            {!isLoading && workspaces.data ? (
              <span className='text-muted-foreground text-xs' data-testid='admin-workspaces-count'>
                {countOf(workspaces.total ?? workspaces.items.length, "workspace")}
                {workspaces.hasNextPage && workspaces.total === null ? "+" : ""}
              </span>
            ) : null}
            <Button
              variant='outline'
              size='sm'
              onClick={() => setOpenFactory({ target: null })}
              data-testid='admin-workspaces-open-factory'
            >
              <OxygenFactoryMark className='size-4' />
              Open Nexus…
            </Button>
            <Button variant='outline' size='sm' onClick={() => refetch()} disabled={isFetching}>
              <ArrowsClockwiseIcon className={`size-4 ${isFetching ? "animate-spin" : ""}`} />
              Refresh
            </Button>
          </div>
        </CardHeader>
        <CardContent className='p-0'>
          <AdminAsync
            query={workspaces}
            noun='workspaces'
            rows={6}
            className='p-4'
            isEmpty={() => workspaces.items.length === 0}
            empty={
              <AdminEmptyState
                icon={FolderOpenIcon}
                title={search ? `No workspaces match "${search}".` : "No workspaces yet."}
                description={
                  search
                    ? "Try a different search term, or clear the filter."
                    : "Workspaces appear here as organizations import or create projects."
                }
              />
            }
          >
            {() => (
              <>
                <Table>
                  <TableHeader>
                    <TableRow className={ADMIN_HEADER_ROW_CLASS}>
                      <AdminTh>Workspace</AdminTh>
                      <AdminTh>Organization</AdminTh>
                      <AdminTh>Status</AdminTh>
                      <AdminTh align='right'>Members</AdminTh>
                      <AdminTh>Last opened</AdminTh>
                      <AdminTh align='right'>
                        <span className='sr-only'>Actions</span>
                      </AdminTh>
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    {workspaces.items.map((w) => (
                      <TableRow
                        key={w.id}
                        className={ADMIN_ROW_CLASS}
                        data-testid={`admin-workspaces-row-${w.id}`}
                        onClick={() => navigate(ROUTES.ADMIN.WORKSPACE_DETAIL(w.id))}
                      >
                        <TableCell>
                          <div className='flex items-center gap-3'>
                            <div className='flex size-8 items-center justify-center bg-muted text-muted-foreground'>
                              <FolderOpenIcon className='size-4' />
                            </div>
                            <div className='flex flex-col'>
                              <span className='font-medium'>{w.name}</span>
                              <div className='flex items-center gap-1.5'>
                                <CopyableId value={w.id} className='text-xs' />
                                <span className='text-muted-foreground text-xs'>
                                  Created {new Date(w.created_at).toLocaleDateString()}
                                </span>
                              </div>
                            </div>
                          </div>
                        </TableCell>
                        <TableCell className='text-muted-foreground text-xs'>
                          {w.org_slug ? `/${w.org_slug}` : <span className='italic'>orphaned</span>}
                        </TableCell>
                        <TableCell>
                          <AdminStatusPill
                            tone={STATUS_PILL[w.status].tone}
                            label={STATUS_PILL[w.status].label}
                          />
                        </TableCell>
                        <TableCell className='text-right tabular-nums'>{w.member_count}</TableCell>
                        <TableCell className='text-muted-foreground text-xs tabular-nums'>
                          {w.last_opened_at ? new Date(w.last_opened_at).toLocaleDateString() : "—"}
                        </TableCell>
                        <TableCell className='text-right'>
                          {w.org_id && w.org_slug && (
                            <Button
                              variant='ghost'
                              size='sm'
                              onClick={(e) => {
                                // The row itself opens the detail page.
                                e.stopPropagation();
                                setOpenFactory({
                                  target: {
                                    workspaceId: w.id,
                                    workspaceName: w.name,
                                    orgId: w.org_id as string,
                                    orgSlug: w.org_slug as string,
                                    orgName:
                                      orgNames.get(w.org_id as string) ?? (w.org_slug as string)
                                  }
                                });
                              }}
                              data-testid={`admin-workspaces-open-factory-${w.id}`}
                            >
                              <OxygenFactoryMark className='size-4' />
                              Open Nexus
                            </Button>
                          )}
                        </TableCell>
                      </TableRow>
                    ))}
                  </TableBody>
                </Table>
                <AdminLoadMore list={workspaces} noun='workspace' />
              </>
            )}
          </AdminAsync>
        </CardContent>
      </Card>
      <OpenFactoryDialog
        open={openFactory !== null}
        onOpenChange={(open) => !open && setOpenFactory(null)}
        initialTarget={openFactory?.target ?? null}
      />
    </AdminPage>
  );
}
