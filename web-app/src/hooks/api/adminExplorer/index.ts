import {
  EXPLORER_PATHS,
  type ExplorerQueryParams,
  type ExplorerRun,
  type ExplorerThread,
  explorerWireParams
} from "@/services/api/adminExplorer";
import { useAdminList } from "../adminList/useAdminList";
import queryKeys from "../queryKey";

/**
 * Explorer threads, a page at a time through the server's `Link`; `total` is the
 * server's count of every match. Render `AdminLoadMore` under the rows.
 */
export const useExplorerThreads = (
  params: ExplorerQueryParams,
  options: { enabled?: boolean } = {}
) =>
  useAdminList<ExplorerThread>({
    queryKey: queryKeys.adminExplorer.threads(),
    path: EXPLORER_PATHS.threads,
    params: explorerWireParams(params),
    enabled: options.enabled ?? true
  });

/** Explorer runs, paged as [`useExplorerThreads`]. */
export const useExplorerRuns = (params: ExplorerQueryParams, options: { enabled?: boolean } = {}) =>
  useAdminList<ExplorerRun>({
    queryKey: queryKeys.adminExplorer.runs(),
    path: EXPLORER_PATHS.runs,
    params: explorerWireParams(params),
    enabled: options.enabled ?? true
  });
