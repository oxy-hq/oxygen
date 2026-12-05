import { useSearchParams } from "react-router-dom";
import { isTabId, type TabId } from "./workspaceModel";

/** The selected tab, kept in `?tab=` (Overview is the bare URL). */
export const useWorkspaceTab = (): [TabId, (next: TabId) => void] => {
  const [searchParams, setSearchParams] = useSearchParams();
  const tabParam = searchParams.get("tab");
  const tab: TabId = isTabId(tabParam) ? tabParam : "overview";
  const setTab = (next: TabId) =>
    setSearchParams(
      (prev) => {
        const params = new URLSearchParams(prev);
        if (next === "overview") params.delete("tab");
        else params.set("tab", next);
        return params;
      },
      { replace: true }
    );
  return [tab, setTab];
};
