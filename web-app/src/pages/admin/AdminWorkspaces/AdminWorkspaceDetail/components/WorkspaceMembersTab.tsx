import { UserIcon, UsersIcon } from "@phosphor-icons/react";
import ROUTES from "@/libs/utils/routes";
import type { AdminWorkspaceDetail } from "@/services/api/adminTenants";
import { AdminDetailTabPanel } from "../../../components/AdminDetailTabs";
import { AdminEmptyState } from "../../../components/AdminEmptyState";
import { AdminLinkedList, AdminLinkedRow } from "../../../components/AdminLinkedRow";
import { AdminSectionLabel } from "../../../components/AdminSectionLabel";
import { AdminStatusPill } from "../../../components/AdminStatusPill";
import { formatCount } from "../../../utils";
import { roleTone } from "./workspaceModel";

/** Members: every direct member, each linking to their user page. */
export const WorkspaceMembersTab = ({ detail }: { detail: AdminWorkspaceDetail }) => (
  <AdminDetailTabPanel>
    <AdminSectionLabel
      trailing={<span className='tabular-nums'>{formatCount(detail.members.length)} total</span>}
    >
      Members
    </AdminSectionLabel>
    {detail.members.length === 0 ? (
      <AdminEmptyState size='inline' icon={UsersIcon} title='No direct members' />
    ) : (
      <AdminLinkedList>
        {detail.members.map((m) => (
          <AdminLinkedRow
            key={m.user_id}
            to={ROUTES.ADMIN.USER_DETAIL(m.user_id)}
            icon={UserIcon}
            primary={m.name || m.email}
            secondary={`${m.email} · joined ${new Date(m.joined_at).toLocaleDateString()}`}
            meta={<AdminStatusPill tone={roleTone(m.role)} label={m.role} />}
          />
        ))}
      </AdminLinkedList>
    )}
  </AdminDetailTabPanel>
);
