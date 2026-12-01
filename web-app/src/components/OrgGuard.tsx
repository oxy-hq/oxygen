import { useEffect } from "react";
import { Navigate, Outlet, useParams } from "react-router-dom";
import IdeUnavailableBanner from "@/components/IdeUnavailableBanner";
import { Spinner } from "@/components/ui/shadcn/spinner";
import { setLastOrgSlug } from "@/libs/utils/lastWorkspace";
import ROUTES from "@/libs/utils/routes";
import useCurrentOrg from "@/stores/useCurrentOrg";
import { useResolveOrgForGuard } from "./useResolveOrgForGuard";

/**
 * Route guard for /:orgSlug/* routes.
 *
 * - Resolves org from slug (member orgs, plus a Global Owner/Admin fallback so
 *   operators can open a tenant they don't belong to), sets Zustand store.
 */
export default function OrgGuard() {
  const { orgSlug } = useParams<{ orgSlug: string }>();
  const { org: matchedOrg, isPending } = useResolveOrgForGuard(orgSlug);
  // Subscribe via selectors so unrelated store fields (e.g. workspace switches)
  // don't re-render the guard on every change.
  const currentOrg = useCurrentOrg((s) => s.org);
  const setOrg = useCurrentOrg((s) => s.setOrg);
  const clearOrg = useCurrentOrg((s) => s.clearOrg);
  const hasWorkspaces = (matchedOrg?.workspace_count ?? 0) > 0;

  useEffect(() => {
    if (matchedOrg) {
      if (matchedOrg.id !== currentOrg?.id) {
        setOrg(matchedOrg);
      }
      if (hasWorkspaces) {
        setLastOrgSlug(matchedOrg.slug);
      }
    }
    if (!isPending && !matchedOrg && currentOrg?.slug === orgSlug) {
      clearOrg();
    }
  }, [
    matchedOrg,
    currentOrg?.id,
    currentOrg?.slug,
    orgSlug,
    isPending,
    hasWorkspaces,
    setOrg,
    clearOrg
  ]);

  if (isPending) {
    return (
      <div className='flex h-full w-full items-center justify-center'>
        <Spinner className='size-6' />
      </div>
    );
  }

  if (!matchedOrg) {
    return <Navigate to={ROUTES.ROOT} replace />;
  }

  return (
    <>
      <Outlet />
      <IdeUnavailableBanner />
    </>
  );
}
