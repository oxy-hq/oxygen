import { BuildingsIcon, TrashIcon } from "@phosphor-icons/react";
import { Button } from "@/components/ui/shadcn/button";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue
} from "@/components/ui/shadcn/select";
import ROUTES from "@/libs/utils/routes";
import type { AdminUserDetail, OrgRoleId } from "@/services/api/adminTenants";
import { AdminEmptyState } from "../../../components/AdminEmptyState";
import { AdminLinkedList, AdminLinkedRow } from "../../../components/AdminLinkedRow";
import { AdminSectionLabel } from "../../../components/AdminSectionLabel";
import { AssignToOrgDialog } from "./AssignToOrgDialog";
import type { UserActions } from "./useUserActions";

type OrgMembership = AdminUserDetail["org_memberships"][number];

/** The role picker and remove button on one org row. */
const OrgMembershipControls = ({
  detail,
  membership: m,
  actions
}: {
  detail: AdminUserDetail;
  membership: OrgMembership;
  actions: UserActions;
}) => (
  <div
    className='flex items-center gap-1'
    onClick={(e) => {
      // Prevent row navigation when interacting with the inline controls.
      e.preventDefault();
      e.stopPropagation();
    }}
  >
    <Select
      value={m.role}
      onValueChange={(v) =>
        actions.updateRole.mutate({
          userId: detail.id,
          orgId: m.org_id,
          role: v as OrgRoleId
        })
      }
      disabled={actions.updateRole.isPending}
    >
      <SelectTrigger className='h-7 w-24 text-xs'>
        <SelectValue />
      </SelectTrigger>
      <SelectContent>
        <SelectItem value='owner'>Owner</SelectItem>
        <SelectItem value='admin'>Admin</SelectItem>
        <SelectItem value='member'>Member</SelectItem>
      </SelectContent>
    </Select>
    <Button
      variant='ghost'
      size='icon'
      className='size-7 text-muted-foreground hover:text-destructive'
      onClick={() => actions.setPendingRemoveOrg({ orgId: m.org_id, orgName: m.org_name })}
      aria-label={`Remove from ${m.org_name}`}
    >
      <TrashIcon className='size-3.5' />
    </Button>
  </div>
);

/** Every organization the user belongs to, each editable in place. */
export const OrgMembershipsSection = ({
  detail,
  actions
}: {
  detail: AdminUserDetail;
  actions: UserActions;
}) => (
  <section id='user-section-orgs' className='scroll-mt-4 space-y-3'>
    <AdminSectionLabel
      trailing={
        <div className='flex items-center gap-2'>
          <span className='tabular-nums'>
            {detail.org_memberships.length.toLocaleString()} total
          </span>
          <AssignToOrgDialog
            userId={detail.id}
            userEmail={detail.email}
            existingOrgIds={detail.org_memberships.map((m) => m.org_id)}
          />
        </div>
      }
    >
      Organization memberships
    </AdminSectionLabel>
    {detail.org_memberships.length === 0 ? (
      <AdminEmptyState
        size='inline'
        icon={BuildingsIcon}
        title='Not a member of any organization'
      />
    ) : (
      <AdminLinkedList>
        {detail.org_memberships.map((m) => (
          <AdminLinkedRow
            key={m.org_id}
            to={ROUTES.ADMIN.ORG_DETAIL(m.org_id)}
            icon={BuildingsIcon}
            primary={m.org_name}
            secondary={`/${m.org_slug} · joined ${new Date(m.joined_at).toLocaleDateString()}`}
            trailing={<OrgMembershipControls detail={detail} membership={m} actions={actions} />}
          />
        ))}
      </AdminLinkedList>
    )}
  </section>
);
