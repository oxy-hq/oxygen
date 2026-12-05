import { TableCell } from "@/components/ui/shadcn/table";
import type { TenantNames } from "@/services/api/airhouseMonitor";
import { AdminTh } from "../../components/AdminTable";
import { TenantLink } from "./TenantLink";

/** The names a row carries, when it carries them (the tenant's own page's rows do not). */
export const namesOf = (row: object): TenantNames | null =>
  "tenant_id" in row ? (row as TenantNames) : null;

/** The tenant column's header, drawn only on the pages that list more than one tenant. */
export const TenantHeader = ({ show }: { show: boolean }): React.ReactNode =>
  show ? <AdminTh>Tenant</AdminTh> : null;

export const TenantCell = ({ row, show }: { row: object; show: boolean }) => {
  const names = namesOf(row);
  return show && names ? (
    <TableCell className='whitespace-nowrap align-top'>
      <TenantLink tenant={names} />
    </TableCell>
  ) : null;
};
