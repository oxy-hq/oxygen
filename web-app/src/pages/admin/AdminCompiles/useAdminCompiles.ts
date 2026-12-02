import { useState } from "react";

import { useCompiles, useCompileWorkspaces } from "@/hooks/api/compiles";

import { WORKSPACE_LIMIT } from "./compilesBrowserModel";
import type { CompilesSelection } from "./useCompilesSelection";

const UUID_RE = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

/**
 * The page's two polls, read through the URL's filters. The workspace rollup feeds the
 * Workspaces column and the overview, so it polls whatever the overview shows; the flat
 * revision list polls only while the overview shows it. Both keep the 5s LiveIndicator
 * cadence and honour the shared pause flag.
 */
export function useAdminCompiles(selection: CompilesSelection) {
  const [paused, setPaused] = useState(false);
  const trimmed = selection.query.trim();
  const status = selection.status || undefined;

  const workspaces = useCompileWorkspaces(
    { limit: WORKSPACE_LIMIT, q: trimmed || undefined, status },
    { paused }
  );

  // The flat list's only server filter is an exact workspace UUID. Only send it
  // when the search box actually holds a UUID — otherwise free text would
  // deserialize-fail (`workspace_id: Option<Uuid>`) into a 400 and blank the
  // table. Non-UUID text simply leaves the list unfiltered.
  const flatVisible = selection.view === "revisions" && !selection.workspace;
  const revisions = useCompiles(
    { limit: 50, workspace_id: UUID_RE.test(trimmed) ? trimmed : undefined, status },
    { paused: paused || !flatVisible }
  );

  return { paused, setPaused, workspaces, revisions };
}
