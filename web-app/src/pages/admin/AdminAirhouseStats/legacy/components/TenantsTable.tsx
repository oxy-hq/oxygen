import { Fragment, useState } from "react";
import { Table, TableBody, TableCell, TableHeader, TableRow } from "@/components/ui/shadcn/table";
import type { TenantStats } from "@/services/api/airhouseStats";
import { ADMIN_HEADER_ROW_CLASS, AdminTh } from "../../../components/AdminTable";
import { StatsTableBox } from "./StatsSection";
import { TenantDetail } from "./TenantDetail";
import { TenantRow } from "./TenantRow";

/**
 * One row per Airhouse tenant, worst first (the server's order). A row opens to
 * show who writes to the tenant and what its compaction last did.
 */
export const TenantsTable = ({
  tenants,
  showQueries
}: {
  tenants: TenantStats[];
  /** The data-plane pods were read, so per-tenant query counts exist. */
  showQueries: boolean;
}) => {
  const [open, setOpen] = useState<string | null>(null);
  return (
    <StatsTableBox>
      <Table className='text-xs'>
        <TableHeader>
          <TableRow className={ADMIN_HEADER_ROW_CLASS}>
            <AdminTh>Tenant</AdminTh>
            <AdminTh>Needs attention</AdminTh>
            <AdminTh align='right'>Stored</AdminTh>
            <AdminTh align='right'>Rows</AdminTh>
            <AdminTh align='right'>Writes, 24 h</AdminTh>
            <AdminTh align='right'>Files</AdminTh>
            <AdminTh align='right'>Waiting</AdminTh>
            <AdminTh>Last merge</AdminTh>
            {showQueries ? <AdminTh align='right'>Queries</AdminTh> : null}
          </TableRow>
        </TableHeader>
        <TableBody>
          {tenants.map((t) => (
            <Fragment key={t.tenant_id}>
              <TenantRow
                tenant={t}
                expanded={open === t.tenant_id}
                showQueries={showQueries}
                onToggle={() => setOpen(open === t.tenant_id ? null : t.tenant_id)}
              />
              {open === t.tenant_id ? (
                <TableRow className='border-border-subtle hover:bg-transparent'>
                  <TableCell colSpan={showQueries ? 9 : 8} className='bg-field p-4'>
                    <TenantDetail tenant={t} />
                  </TableCell>
                </TableRow>
              ) : null}
            </Fragment>
          ))}
        </TableBody>
      </Table>
    </StatsTableBox>
  );
};
