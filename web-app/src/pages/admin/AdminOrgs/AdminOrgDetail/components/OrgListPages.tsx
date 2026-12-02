import { FolderOpenIcon, UsersIcon } from "@phosphor-icons/react";
import type { AdminOrgDetail } from "@/services/api/adminTenants";
import { AdminEmptyState } from "../../../components/AdminEmptyState";
import { AdminLinkedList, AdminLinkedRow } from "../../../components/AdminLinkedRow";
import { AdminSectionLabel } from "../../../components/AdminSectionLabel";
import { formatCount } from "../../../utils";
import { RoleBadge, WorkspaceStatusPill } from "./StatusBadges";

/**
 * The Members and Workspaces pages with nothing under them selected: the whole list.
 *
 * Each row is a link to that member or workspace one tier further right, so the pane
 * and the column beside it are two views of the same list: the column for the keyboard,
 * this for the columns of detail (email, role, status, age) the column has no room for.
 */
export const OrgMembersPage = ({
  detail,
  itemHref
}: {
  detail: AdminOrgDetail;
  itemHref: (userId: string) => string;
}) => (
  <section className='space-y-3' data-testid='admin-org-page-members'>
    <AdminSectionLabel
      trailing={<span className='tabular-nums'>{formatCount(detail.owners.length)} total</span>}
    >
      Members
    </AdminSectionLabel>
    {detail.owners.length === 0 ? (
      <AdminEmptyState size='inline' icon={UsersIcon} title='No members yet' />
    ) : (
      <AdminLinkedList>
        {detail.owners.map((m) => (
          <AdminLinkedRow
            key={m.user_id}
            to={itemHref(m.user_id)}
            icon={UsersIcon}
            primary={m.name || m.email}
            secondary={m.email}
            meta={<RoleBadge role={m.role} />}
          />
        ))}
      </AdminLinkedList>
    )}
  </section>
);

export const OrgWorkspacesPage = ({
  detail,
  itemHref
}: {
  detail: AdminOrgDetail;
  itemHref: (workspaceId: string) => string;
}) => (
  <section className='space-y-3' data-testid='admin-org-page-workspaces'>
    <AdminSectionLabel
      trailing={<span className='tabular-nums'>{formatCount(detail.workspaces.length)} total</span>}
    >
      Workspaces
    </AdminSectionLabel>
    {detail.workspaces.length === 0 ? (
      <AdminEmptyState size='inline' icon={FolderOpenIcon} title='No workspaces yet' />
    ) : (
      <AdminLinkedList>
        {detail.workspaces.map((w) => (
          <AdminLinkedRow
            key={w.id}
            to={itemHref(w.id)}
            icon={FolderOpenIcon}
            primary={w.name}
            secondary={`Created ${new Date(w.created_at).toLocaleDateString()}`}
            meta={<WorkspaceStatusPill status={w.status} />}
          />
        ))}
      </AdminLinkedList>
    )}
  </section>
);
