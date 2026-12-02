import { useState } from "react";
import { Table, TableBody, TableHeader, TableRow } from "@/components/ui/shadcn/table";
import { ADMIN_HEADER_ROW_CLASS, AdminTh } from "@/pages/admin/components/AdminTable";
import type { AirhouseFleetRow as Row } from "@/services/api/airhouseAdmin";
import { AirhouseFleetRow } from "./AirhouseFleetRow";

/**
 * Provisioned warehouses as the triage table: one dense row each, opening in place.
 *
 * The overview shows the whole fleet in it and an org's page shows that org's slice, so
 * "compare this tenant against the rest" reads the same at both levels. Which row is
 * open is this table's own state: it is a glance, not a place to link to.
 */
export const AirhouseFleetTable = ({ rows }: { rows: readonly Row[] }) => {
  const [openRow, setOpenRow] = useState<string | null>(null);
  return (
    <Table>
      <TableHeader>
        <TableRow className={ADMIN_HEADER_ROW_CLASS}>
          <AdminTh>Workspace</AdminTh>
          <AdminTh>Org</AdminTh>
          <AdminTh>Tenant</AdminTh>
          {/* Below 2xl the table sits beside the column rail and cannot fit six columns;
              bucket and prefix are in every row's expanded facts. */}
          <AdminTh className='max-2xl:hidden'>Storage</AdminTh>
          <AdminTh align='right'>SA rotated</AdminTh>
          <AdminTh align='right'>Status</AdminTh>
        </TableRow>
      </TableHeader>
      <TableBody>
        {rows.map((r) => (
          <AirhouseFleetRow
            key={r.workspace_id}
            row={r}
            expanded={openRow === r.workspace_id}
            onToggle={() => setOpenRow((cur) => (cur === r.workspace_id ? null : r.workspace_id))}
          />
        ))}
      </TableBody>
    </Table>
  );
};
