import ROUTES from "@/libs/utils/routes";
import useCurrentOrg from "@/stores/useCurrentOrg";

/** The decisions route table scoped to the current org + workspace. */
export const useDecisionRoutes = () => {
  const orgSlug = useCurrentOrg((s) => s.org?.slug) ?? "";
  return ROUTES.ORG(orgSlug).WORKSPACE().IDE.DECISIONS;
};
