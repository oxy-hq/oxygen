import { useMemo } from "react";
import { useAdminAppByPath } from "@/hooks/api/customApps/useCustomApps";
import type { CustomApp } from "@/types/apps";

/**
 * The app the `:orgSlug/:appSlug` route segments point at, read on its own.
 *
 * This used to walk every page of the registry and find the app in it, so a deep link
 * to an app waited on the whole fleet before it painted — one request per hundred apps,
 * in sequence, and "No app at …" could only be said once the last page had landed. It is
 * now one `?org=&slug=` request, and `null` from it is a real answer: no such app in the
 * caller's scope.
 *
 * Shared by the console, the preview stage and the popped-out dossier window, so all
 * three resolve an app the same way. The window is a separate browsing context with its
 * own QueryClient, which used to mean a second full walk; now it is one more request.
 */
export function useAdminAppRegistry(orgSlug?: string, appSlug?: string) {
  const byPath = useAdminAppByPath(orgSlug, appSlug);
  const selectedKey = useMemo(
    () => (orgSlug && appSlug ? `${orgSlug}/${appSlug}` : null),
    [orgSlug, appSlug]
  );
  const selected: CustomApp | null = byPath.data ?? null;
  return {
    selected,
    selectedKey,
    /** The route names an app and the server has not answered yet. */
    isLoading: Boolean(selectedKey) && byPath.isLoading,
    error: byPath.error,
    refetch: byPath.refetch
  };
}
