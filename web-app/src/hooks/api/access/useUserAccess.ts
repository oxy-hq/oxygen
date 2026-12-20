import { useMutation, useQuery } from "@tanstack/react-query";
import { AccessControlService } from "@/services/api/accessControl";
import type { ExplainRequest } from "@/types/accessControl";
import { accessKeys } from "./accessKeys";

/** Everything one person can reach, from `GET /admin/users/{id}/access`. */
export const useUserAccess = (userId: string | undefined) =>
  useQuery({
    queryKey: accessKeys.userAccess(userId ?? ""),
    queryFn: () => AccessControlService.userAccess(userId as string),
    enabled: !!userId
  });

/** "Can this person…": a read, so a mutation only because the question is the input. */
export const useExplainAccess = () =>
  useMutation({ mutationFn: (body: ExplainRequest) => AccessControlService.explain(body) });
