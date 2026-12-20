import { useMemo, useState } from "react";
import { useCreateAppAdmin } from "@/hooks/api/access/useAppAdmins";
import type { DelegationBound } from "@/hooks/api/access/useDelegationBound";
import { useDrainedAdminOrgs } from "@/hooks/api/adminTenants";
import {
  choiceFromExpiry,
  type ExpiryChoice,
  expiryError,
  resolveExpiry
} from "@/pages/admin/AdminAppAdmins/grantTiming";
import type { AppAdmin, PlatformRoleId } from "@/types/access";

/** The grant dialog's state, the orgs its scope picker may offer, and its one write. */
export const useGrantDialog = ({
  userEmail,
  existing,
  bound,
  onClose
}: {
  userEmail: string;
  existing?: AppAdmin;
  bound: DelegationBound;
  onClose: () => void;
}) => {
  const create = useCreateAppAdmin();
  const [role, setRole] = useState<PlatformRoleId>(
    existing?.role ?? bound.issuableRoles[0] ?? "app_operator"
  );
  const [bounded, setBounded] = useState(existing ? !existing.scope_all : false);
  const [orgIds, setOrgIds] = useState<string[]>(existing?.scope_org_ids ?? []);
  const [expiry, setExpiry] = useState<ExpiryChoice>(() => choiceFromExpiry(existing?.expires_at));

  // Only once the operator chooses to bound the grant — most are unbounded, and opening
  // this dialog should not pull the org directory. Drained: a picker capped at 50
  // silently cannot reach the 51st org.
  const {
    orgs: allOrgs,
    isLoading,
    isDraining,
    isIncomplete,
    error,
    refetch
  } = useDrainedAdminOrgs({ enabled: bounded });
  // A bounded operator can only bound a grant to orgs inside their own reach; the server
  // refuses anything wider, so offering the rest would be offering a 403.
  const orgs = useMemo(
    () => (bound.scopeAll ? allOrgs : allOrgs.filter((o) => bound.scopeOrgIds.includes(o.id))),
    [allOrgs, bound.scopeAll, bound.scopeOrgIds]
  );

  const expiryInvalid = expiryError(expiry, new Date()) !== null;
  const submit = () => {
    if (expiryInvalid) return;
    create.mutate(
      {
        email: userEmail,
        role,
        expires_at: resolveExpiry(expiry, new Date()),
        ...(bounded ? { scope_org_ids: orgIds } : {})
      },
      { onSuccess: onClose }
    );
  };

  const toggleOrg = (id: string) =>
    setOrgIds((prev) => (prev.includes(id) ? prev.filter((o) => o !== id) : [...prev, id]));

  return {
    create,
    role,
    setRole,
    bounded,
    setBounded,
    orgIds,
    expiry,
    setExpiry,
    expiryInvalid,
    toggleOrg,
    orgs,
    orgsLoading: isLoading || isDraining,
    isIncomplete,
    orgsError: error,
    refetchOrgs: refetch,
    submit
  };
};

export type GrantDialogState = ReturnType<typeof useGrantDialog>;
