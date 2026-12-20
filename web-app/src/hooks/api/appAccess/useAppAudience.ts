import { useQuery } from "@tanstack/react-query";
import { AccessControlService } from "@/services/api/accessControl";
import type { AppAudience } from "@/types/accessControl";
import type { AccessScope } from "./useAppAccess";

/** Prefix of every audience key, so a save can refresh them all. */
export const APP_AUDIENCE_KEY = ["app-access", "audience"] as const;

/** Whether this door has an audience endpoint. The partner console does not. */
export const hasAudience = (scope: AccessScope): boolean =>
  scope.kind === "org" || scope.kind === "admin";

/**
 * Who can open an app, as saved: the tenant door or the staff door. A partner scope
 * never fetches (`hasAudience` is false), so the dialog draws no section there.
 */
export const useAppAudience = (scope: AccessScope, appId: string | null) =>
  useQuery({
    queryKey: [...APP_AUDIENCE_KEY, scope.kind, scope.kind === "org" ? scope.orgId : "", appId],
    queryFn: (): Promise<AppAudience> => {
      const id = appId as string;
      return scope.kind === "org"
        ? AccessControlService.orgAudience(scope.orgId, id)
        : AccessControlService.adminAudience(id);
    },
    enabled: !!appId && hasAudience(scope)
  });
