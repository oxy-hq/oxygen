import { EnvelopeIcon, TrashIcon } from "@phosphor-icons/react";
import { Button } from "@/components/ui/shadcn/button";
import ROUTES from "@/libs/utils/routes";
import type { AdminUserDetail } from "@/services/api/adminTenants";
import { AdminLinkedList, AdminLinkedRow } from "../../../components/AdminLinkedRow";
import { AdminSectionLabel } from "../../../components/AdminSectionLabel";
import { ADMIN_TONE } from "../../../components/adminTone";
import type { UserActions } from "./useUserActions";

type Invitation = AdminUserDetail["invitations"][number];

const InvitationControls = ({
  detail,
  invitation: inv,
  actions
}: {
  detail: AdminUserDetail;
  invitation: Invitation;
  actions: UserActions;
}) => (
  <div
    className='flex items-center gap-2'
    onClick={(e) => {
      e.preventDefault();
      e.stopPropagation();
    }}
  >
    <span
      className={
        inv.is_expired ? `${ADMIN_TONE.warn.text} text-xs` : "text-muted-foreground text-xs"
      }
    >
      {inv.is_expired ? "Expired" : "Pending"} {new Date(inv.expires_at).toLocaleDateString()}
    </span>
    <Button
      variant='ghost'
      size='icon'
      className='size-7 text-muted-foreground hover:text-destructive'
      disabled={actions.revokeInvitation.isPending}
      onClick={() =>
        actions.revokeInvitation.mutate({
          userId: detail.id,
          invitationId: inv.id,
          orgId: inv.org_id
        })
      }
      aria-label={`Revoke invitation to ${inv.org_name}`}
    >
      <TrashIcon className='size-3.5' />
    </Button>
  </div>
);

const inviteTotals = (invitations: Invitation[]) => {
  const expired = invitations.filter((inv) => inv.is_expired).length;
  const total = `${invitations.length.toLocaleString()} total`;
  return expired > 0 ? `${expired.toLocaleString()} expired · ${total}` : total;
};

/**
 * Invitations sit between memberships and workspaces because they are the
 * "offered but not taken up" case — the first thing to check when the
 * membership list above is empty and someone can't get in.
 */
export const InvitationsSection = ({
  detail,
  actions
}: {
  detail: AdminUserDetail;
  actions: UserActions;
}) => {
  if (detail.invitations.length === 0) return null;
  return (
    <section id='user-section-invitations' className='scroll-mt-4 space-y-3'>
      <AdminSectionLabel
        trailing={<span className='tabular-nums'>{inviteTotals(detail.invitations)}</span>}
      >
        Invitations
      </AdminSectionLabel>
      <AdminLinkedList>
        {detail.invitations.map((inv) => (
          <AdminLinkedRow
            key={inv.id}
            to={ROUTES.ADMIN.ORG_DETAIL(inv.org_id)}
            icon={EnvelopeIcon}
            primary={inv.org_name}
            secondary={`/${inv.org_slug} · ${inv.role} · invited ${new Date(
              inv.created_at
            ).toLocaleDateString()}`}
            trailing={<InvitationControls detail={detail} invitation={inv} actions={actions} />}
          />
        ))}
      </AdminLinkedList>
    </section>
  );
};
