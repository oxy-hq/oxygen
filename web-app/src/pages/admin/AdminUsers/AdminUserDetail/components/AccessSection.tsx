import { CircleNotchIcon, TrashIcon } from "@phosphor-icons/react";
import { Button } from "@/components/ui/shadcn/button";
import type { AdminUserDetail } from "@/services/api/adminTenants";
import { AdminSectionLabel } from "../../../components/AdminSectionLabel";
import { PlatformAccessCard } from "./PlatformAccessCard";
import type { UserActions } from "./useUserActions";

const AccountStatusCard = ({
  detail,
  actions
}: {
  detail: AdminUserDetail;
  actions: UserActions;
}) => {
  const { setStatus, handleReactivate, setConfirmDeactivate } = actions;
  const isDeleted = detail.status === "deleted";
  return (
    <section className='space-y-4 border border-border/60 bg-card p-6'>
      <div className='space-y-1'>
        <h3 className='font-semibold text-md'>Account status</h3>
        <p className='text-muted-foreground text-xs'>
          Deactivated users cannot sign in. Existing org and workspace memberships are preserved and
          re-applied on reactivation.
        </p>
      </div>
      <div className='flex items-center justify-between border border-border/60 bg-muted/30 p-4'>
        <div className='space-y-1'>
          <div className='font-medium text-xs'>Status: {isDeleted ? "Deactivated" : "Active"}</div>
          <div className='text-muted-foreground text-xs'>
            Email {detail.email_verified ? "verified" : "not yet verified"} · Joined{" "}
            {new Date(detail.created_at).toLocaleDateString()}
          </div>
        </div>
        {isDeleted ? (
          <Button size='sm' onClick={handleReactivate} disabled={setStatus.isPending}>
            {setStatus.isPending ? <CircleNotchIcon className='size-3 animate-spin' /> : null}
            Reactivate
          </Button>
        ) : (
          <Button
            variant='outline'
            size='sm'
            className='text-destructive hover:bg-destructive/10 hover:text-destructive'
            onClick={() => setConfirmDeactivate(true)}
            disabled={setStatus.isPending}
          >
            <TrashIcon className='size-3' />
            Deactivate
          </Button>
        )}
      </div>
    </section>
  );
};

/** Platform standing, then the routine account-status control. */
export const AccessSection = ({
  detail,
  actions
}: {
  detail: AdminUserDetail;
  actions: UserActions;
}) => (
  <section id='user-section-settings' className='scroll-mt-4 space-y-3'>
    <AdminSectionLabel>Access</AdminSectionLabel>

    {/* Above account status on purpose: staff standing is the consequential fact on
        this page — it is reach into tenants this person is not a member of — where
        deactivation is routine. Renders nothing without `manage_platform_grants`. */}
    <PlatformAccessCard userEmail={detail.email} />

    <AccountStatusCard detail={detail} actions={actions} />
  </section>
);
