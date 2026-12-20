import { type FormEvent, useMemo, useState } from "react";
import { useAppAdmins, useCreateAppAdmin } from "@/hooks/api/access/useAppAdmins";
import type { DelegationBound } from "@/hooks/api/access/useDelegationBound";
import { useDrainedAdminOrgs } from "@/hooks/api/adminTenants";
import type { AppAdmin, PlatformRoleId } from "@/types/access";
import { choiceFromExpiry, type ExpiryChoice, expiryError, resolveExpiry } from "../grantTiming";

/**
 * The grant form's state and its one write.
 *
 * **Mount-time initialisation, not an effect.** The parent remounts the form (via a `key`)
 * when Edit is pressed, so `editing` is read once on the way in; see `GrantForm`.
 */
export const useGrantForm = ({
  editing,
  onCancel,
  bound
}: {
  editing?: AppAdmin;
  onCancel: () => void;
  bound: DelegationBound;
}) => {
  const create = useCreateAppAdmin();
  const { data: admins = [] } = useAppAdmins();
  const [email, setEmail] = useState(editing?.email ?? "");
  // App Operator is the default because it is the least privileged of the two. The API
  // defaults to Global Admin for compatibility with clients that send only an email;
  // a human standing in front of a picker should start at the narrow end.
  // Least privilege first, and never a role this operator cannot issue: defaulting to
  // `app_operator` unconditionally would be right for a Global Admin and wrong for a
  // future tier that cannot issue even that — `issuableRoles` is the authority.
  const [role, setRole] = useState<PlatformRoleId>(
    editing?.role ?? bound.issuableRoles[0] ?? "app_operator"
  );
  const [bounded, setBounded] = useState(editing ? !editing.scope_all : false);
  const [orgIds, setOrgIds] = useState<string[]>(editing?.scope_org_ids ?? []);
  // The whole stored state, so saving "None" over a grant that had an expiry clears it.
  const [expiry, setExpiry] = useState<ExpiryChoice>(() => choiceFromExpiry(editing?.expires_at));

  // Only fetched once the operator actually chooses to bound the grant — most grants
  // are unbounded, and this page shouldn't pull the org directory to render a form.
  // Drained: a picker capped at 50 silently cannot assign the 51st org.
  const {
    orgs: allOrgs,
    isLoading,
    isDraining,
    isIncomplete,
    error,
    refetch
  } = useDrainedAdminOrgs({ enabled: bounded });
  // A bounded operator may only put orgs from their OWN scope inside a grant — the
  // server refuses anything wider (`Scope::contains`). Offering the full directory here
  // would be offering a 403, and would also leak which tenants exist to someone whose
  // grant deliberately does not reach them.
  const orgs = useMemo(
    () => (bound.scopeAll ? allOrgs : allOrgs.filter((o) => bound.scopeOrgIds.includes(o.id))),
    [allOrgs, bound.scopeAll, bound.scopeOrgIds]
  );

  // The endpoint UPSERTS: submitting an email that already holds a grant replaces its
  // role and scope outright. A form that says "Grant access" and shows nothing else
  // therefore hides a destructive edit — an owner could type a Global Admin's address,
  // leave the defaults, and silently downgrade them. The list is already in hand, so
  // say so before the fact rather than reporting it in a toast afterwards.
  const trimmed = email.trim().toLowerCase();
  const replacing = trimmed ? admins.find((a) => a.email.toLowerCase() === trimmed) : undefined;

  const submit = (e: FormEvent<HTMLFormElement>) => {
    e.preventDefault();
    if (!trimmed || expiryError(expiry, new Date())) return;
    create.mutate(
      {
        email: trimmed,
        role,
        expires_at: resolveExpiry(expiry, new Date()),
        ...(bounded ? { scope_org_ids: orgIds } : {})
      },
      {
        // Leaving edit mode remounts the form (the parent bumps its nonce), which IS
        // the reset — so there is no field-by-field clearing here to fall out of sync.
        // The hand-rolled version reset email, orgIds and bounded but not `role`, so
        // after saving a Global Admin the next grant started pre-selected at the BROAD
        // role, quietly contradicting the least-privilege default above.
        //
        // Safe on this path: the mutation-level `onSuccess` in `useCreateAppAdmin` fires
        // the toast and the cache invalidation before this callback runs, so unmounting
        // here loses nothing.
        onSuccess: () => onCancel()
      }
    );
  };

  const toggleOrg = (id: string) =>
    setOrgIds((prev) => (prev.includes(id) ? prev.filter((o) => o !== id) : [...prev, id]));

  return {
    create,
    email,
    setEmail,
    role,
    setRole,
    bounded,
    setBounded,
    orgIds,
    expiry,
    setExpiry,
    expiryInvalid: expiryError(expiry, new Date()) !== null,
    toggleOrg,
    orgs,
    // See AssignToOrgDialog: a scope picker that reports "No organizations found" mid-drain
    // is telling an operator the org they want does not exist.
    orgsLoading: isLoading || isDraining,
    isIncomplete,
    orgsError: error,
    refetchOrgs: refetch,
    trimmed,
    replacing,
    submit
  };
};

export type GrantFormState = ReturnType<typeof useGrantForm>;
