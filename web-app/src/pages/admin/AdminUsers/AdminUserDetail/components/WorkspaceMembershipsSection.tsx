import { FolderOpenIcon } from "@phosphor-icons/react";
import ROUTES from "@/libs/utils/routes";
import type { AdminUserDetail } from "@/services/api/adminTenants";
import { AdminEmptyState } from "../../../components/AdminEmptyState";
import { AdminLinkedList, AdminLinkedRow } from "../../../components/AdminLinkedRow";
import { AdminSectionLabel } from "../../../components/AdminSectionLabel";
import { AdminStatusPill } from "../../../components/AdminStatusPill";
import { roleTone } from "./userModel";

/** The workspaces the user belongs to directly. */
export const WorkspaceMembershipsSection = ({ detail }: { detail: AdminUserDetail }) => (
  <section id='user-section-workspaces' className='scroll-mt-4 space-y-3'>
    <AdminSectionLabel
      trailing={
        <span className='tabular-nums'>
          {detail.workspace_memberships.length.toLocaleString()} total
        </span>
      }
    >
      Workspace memberships
    </AdminSectionLabel>
    {detail.workspace_memberships.length === 0 ? (
      <AdminEmptyState
        size='inline'
        icon={FolderOpenIcon}
        title='No direct workspace memberships'
        description='Access flows through the organization role only.'
      />
    ) : (
      <AdminLinkedList>
        {detail.workspace_memberships.map((w) => (
          <AdminLinkedRow
            key={w.workspace_id}
            to={ROUTES.ADMIN.WORKSPACE_DETAIL(w.workspace_id)}
            icon={FolderOpenIcon}
            primary={w.workspace_name}
            secondary={`Joined ${new Date(w.joined_at).toLocaleDateString()}`}
            meta={<AdminStatusPill tone={roleTone(w.role)} label={w.role} />}
          />
        ))}
      </AdminLinkedList>
    )}
  </section>
);
