import { useQuery } from "@tanstack/react-query";
import { AccessControlService } from "@/services/api/accessControl";
import queryKeys from "../queryKey";

/**
 * Every role the org hands out, for its own officers (Settings, Roles). `enabled` is the
 * viewer being one: the server refuses anyone else, so nobody else asks.
 */
export const useOrgRoleMap = (orgId: string, enabled: boolean) =>
  useQuery({
    queryKey: queryKeys.appAccess.roleMap(orgId),
    queryFn: () => AccessControlService.orgRoleMap(orgId),
    enabled: enabled && !!orgId
  });
