import { type QueryClient, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { CustomAppPausesService } from "@/services/api/customAppPauses";
import type { AppPauseBody, FunctionFailureQuery, FunctionPauseBody } from "@/types/appPauses";
import { pauseKeys } from "./pauseKeys";

/** The app's pause and every per-function pause that still holds. */
export function useFunctionsAccess(id: string | undefined) {
  return useQuery({
    queryKey: pauseKeys.functionsAccess(id ?? ""),
    queryFn: () => CustomAppPausesService.getFunctionsAccess(id as string),
    enabled: !!id
  });
}

/**
 * What a pause changes on screen: the state itself, the function list (each row's
 * `pause`, a schedule's health), the fleet's rows (`functions_paused`) and the failing
 * functions' "paused" marks. A prefix on each, so no environment or page is missed.
 */
function refreshAfterPause(qc: QueryClient, id: string) {
  void qc.invalidateQueries({ queryKey: pauseKeys.functionsAccess(id) });
  void qc.invalidateQueries({ queryKey: ["customApps", "functions", id] });
  void qc.invalidateQueries({ queryKey: ["customApps", "pages"] });
  void qc.invalidateQueries({ queryKey: ["customApps", "byPath"] });
  void qc.invalidateQueries({ queryKey: ["customApps", "detail", id] });
  void qc.invalidateQueries({ queryKey: pauseKeys.allFunctionFailures() });
}

/** Pause or resume every function of the app. The caller shows a failure. */
export function useSetFunctionsAccess(id: string) {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (body: AppPauseBody) => CustomAppPausesService.setFunctionsAccess(id, body),
    onSuccess: () => refreshAfterPause(qc, id)
  });
}

/** Pause or resume one function, or only its schedule. The caller shows a failure. */
export function useSetFunctionAccess(id: string) {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: ({ name, body }: { name: string; body: FunctionPauseBody }) =>
      CustomAppPausesService.setFunctionAccess(id, name, body),
    onSuccess: () => refreshAfterPause(qc, id)
  });
}

/** Production's failing functions over a window, grouped by app and function. */
export function useFunctionFailures(query: FunctionFailureQuery) {
  return useQuery({
    queryKey: pauseKeys.functionFailures(query),
    queryFn: () => CustomAppPausesService.functionFailures(query)
  });
}
