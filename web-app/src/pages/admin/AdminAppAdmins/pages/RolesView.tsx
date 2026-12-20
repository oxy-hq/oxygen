import { CheckIcon, ShieldCheckIcon } from "@phosphor-icons/react";
import { Card, CardContent } from "@/components/ui/shadcn/card";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow
} from "@/components/ui/shadcn/table";
import { useAccessCatalog } from "@/hooks/api/access/useAccessCatalog";
import type { AccessCatalog, CatalogRole } from "@/types/accessControl";
import { AdminAsync } from "../../components/AdminAsync";
import { AdminEmptyState } from "../../components/AdminEmptyState";

/** One line per role: what it is for, and whether a person can be given it. */
const RoleLines = ({ roles }: { roles: CatalogRole[] }) => (
  <ul className='space-y-1.5' data-testid='admin-roles-lines'>
    {roles.map((role) => (
      <li key={role.id} className='text-xs' data-testid={`admin-roles-line-${role.id}`}>
        <span className='font-medium'>{role.label}</span>
        <span className='text-muted-foreground'> · {role.summary}</span>
        <span className='text-muted-foreground'>
          {" · "}
          {role.grantable ? "Can be granted to a person" : "Not granted to a person"}
        </span>
      </li>
    ))}
  </ul>
);

/** The matrix: capabilities down, roles across, a check where the role holds it. */
const RoleMatrix = ({ catalog }: { catalog: AccessCatalog }) => (
  <Card>
    <CardContent className='p-0'>
      <Table data-testid='admin-roles-matrix'>
        <TableHeader>
          <TableRow>
            <TableHead>Capability</TableHead>
            {catalog.roles.map((role) => (
              <TableHead key={role.id} className='text-center'>
                {role.label}
              </TableHead>
            ))}
          </TableRow>
        </TableHeader>
        <TableBody>
          {catalog.capabilities.map((cap) => (
            <TableRow key={cap.id} data-testid={`admin-roles-row-${cap.id}`}>
              <TableCell>
                <div className='text-xs'>{cap.label}</div>
                <div className='text-muted-foreground text-xs'>{cap.summary}</div>
              </TableCell>
              {catalog.roles.map((role) => {
                const held = role.capabilities.includes(cap.id);
                return (
                  <TableCell
                    key={role.id}
                    className='text-center'
                    data-testid={`admin-roles-cell-${role.id}-${cap.id}`}
                    data-held={held ? "true" : "false"}
                  >
                    {held ? <CheckIcon className='mx-auto size-3.5' aria-hidden /> : null}
                    <span className='sr-only'>{held ? "Yes" : "No"}</span>
                  </TableCell>
                );
              })}
            </TableRow>
          ))}
        </TableBody>
      </Table>
    </CardContent>
  </Card>
);

/** Which capabilities each platform role holds, read from the server's own model. */
export function RolesView() {
  const catalog = useAccessCatalog();
  return (
    <div className='space-y-4' data-testid='admin-roles'>
      <AdminAsync
        query={catalog}
        noun='roles'
        rows={4}
        isEmpty={(c) => (c.roles ?? []).length === 0}
        empty={<AdminEmptyState icon={ShieldCheckIcon} title='No roles in the catalog.' />}
      >
        {(c) => (
          <>
            <RoleLines roles={c.roles} />
            <RoleMatrix catalog={{ ...c, capabilities: c.capabilities ?? [] }} />
          </>
        )}
      </AdminAsync>
    </div>
  );
}
