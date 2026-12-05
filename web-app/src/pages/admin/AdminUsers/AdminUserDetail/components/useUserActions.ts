import { useState } from "react";
import {
  useRemoveUserFromOrg,
  useRevokeUserInvitation,
  useSetUserStatus,
  useUpdateUserOrgRole
} from "@/hooks/api/adminTenants/useAdminUsers";
import type { AdminUserDetail } from "@/services/api/adminTenants";

/** Every write the user page makes, with the confirmation state two of them need. */
export const useUserActions = (detail: AdminUserDetail) => {
  const [confirmDeactivate, setConfirmDeactivate] = useState(false);
  const [pendingRemoveOrg, setPendingRemoveOrg] = useState<{
    orgId: string;
    orgName: string;
  } | null>(null);

  const setStatus = useSetUserStatus();
  const updateRole = useUpdateUserOrgRole();
  const removeFromOrg = useRemoveUserFromOrg();
  const revokeInvitation = useRevokeUserInvitation();

  const handleDeactivate = () => {
    setStatus.mutate(
      { userId: detail.id, status: "deleted" },
      { onSuccess: () => setConfirmDeactivate(false) }
    );
  };
  const handleReactivate = () => {
    setStatus.mutate({ userId: detail.id, status: "active" });
  };
  const handleRemove = () => {
    if (!pendingRemoveOrg) return;
    removeFromOrg.mutate(
      { userId: detail.id, orgId: pendingRemoveOrg.orgId },
      { onSettled: () => setPendingRemoveOrg(null) }
    );
  };

  return {
    confirmDeactivate,
    setConfirmDeactivate,
    pendingRemoveOrg,
    setPendingRemoveOrg,
    setStatus,
    updateRole,
    removeFromOrg,
    revokeInvitation,
    handleDeactivate,
    handleReactivate,
    handleRemove
  };
};

export type UserActions = ReturnType<typeof useUserActions>;
