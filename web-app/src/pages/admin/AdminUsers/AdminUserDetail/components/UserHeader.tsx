import { CircleNotchIcon, ShieldCheckIcon, TrashIcon, UserIcon } from "@phosphor-icons/react";
import { Button } from "@/components/ui/shadcn/button";
import type { AdminUserDetail } from "@/services/api/adminTenants";
import { AdminDetailHeader } from "../../../components/AdminDetailHeader";
import { AdminStatusPill, type AdminStatusTone } from "../../../components/AdminStatusPill";
import type { UserActions } from "./useUserActions";

const accountStatus = (detail: AdminUserDetail): { tone: AdminStatusTone; label: string } => {
  if (detail.status === "deleted") return { tone: "danger", label: "Deactivated" };
  return detail.email_verified
    ? { tone: "ok", label: "Active" }
    : { tone: "warn", label: "Unverified" };
};

/** The title block: who, their standing, and the deactivate / reactivate action. */
export const UserHeader = ({
  detail,
  actions
}: {
  detail: AdminUserDetail;
  actions: UserActions;
}) => {
  const { setStatus, handleReactivate, setConfirmDeactivate } = actions;
  const status = accountStatus(detail);
  return (
    <AdminDetailHeader
      icon={UserIcon}
      title={detail.name || detail.email}
      subtitle={
        <>
          <span className='font-mono text-xs'>{detail.email}</span>
          {detail.is_app_admin ? (
            <span className='inline-flex items-center gap-1 text-foreground/80'>
              <ShieldCheckIcon className='size-3.5' />
              Global admin
            </span>
          ) : null}
        </>
      }
      status={<AdminStatusPill tone={status.tone} label={status.label} />}
      actions={
        detail.status === "deleted" ? (
          <Button size='sm' onClick={handleReactivate} disabled={setStatus.isPending}>
            {setStatus.isPending ? <CircleNotchIcon className='size-3.5 animate-spin' /> : null}
            Reactivate
          </Button>
        ) : (
          <Button
            variant='outline'
            size='sm'
            className='text-destructive hover:bg-destructive/10 hover:text-destructive'
            onClick={() => setConfirmDeactivate(true)}
          >
            <TrashIcon className='size-3.5' />
            Deactivate
          </Button>
        )
      }
    />
  );
};
