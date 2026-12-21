import type { SettingsSection } from "@/components/settings/settingsRoute";
import useCanUsePreviews from "@/hooks/useCanUsePreviews";
import { useRole } from "@/hooks/useRole";
import { canUseFactory } from "@/libs/utils/factoryAccess";
import useCurrentOrg from "@/stores/useCurrentOrg";
import useCurrentWorkspace from "@/stores/useCurrentWorkspace";
import {
  type NavPart,
  type NavVisibilityContext,
  navItemFor,
  type VisibleNavGroup,
  visibleNavGroups,
  visibleParts
} from "./nav";

/** What the nav's gates read, from the live role, org and workspace. */
function useNavVisibilityContext(): NavVisibilityContext {
  const { org } = useCurrentOrg();
  const role = useCurrentOrg((s) => s.role);
  const { workspace } = useCurrentWorkspace();
  const { is } = useRole();
  const isStaff = !!useCanUsePreviews();

  return {
    isOrgAdmin: is.orgAdmin,
    isWorkspaceAdmin: is.workspaceAdmin,
    isStaff,
    canUseFactory: canUseFactory(workspace),
    hasOrg: !!org && !!role,
    hasWorkspace: !!workspace,
    orgName: org?.name
  };
}

/**
 * The settings nav the signed-in viewer sees, from the live role, org and workspace. The page
 * renders it; a section that links to another (API tokens' guide pointing at Secrets) asks it
 * whether the viewer could follow that link, so the two never disagree.
 */
export function useVisibleNavGroups(): VisibleNavGroup[] {
  return visibleNavGroups(useNavVisibilityContext());
}

/**
 * The parts of one page the viewer may see, by the same gates as the nav. A merged page draws
 * these and nothing else, so a tab can never show what its old page's gate would have hidden.
 */
export function useVisibleParts(section: SettingsSection): NavPart[] {
  const ctx = useNavVisibilityContext();
  const item = navItemFor(section);
  return item ? visibleParts(item, ctx) : [];
}

/** Whether the viewer's nav holds `section`. */
export function useCanOpenSection(section: SettingsSection): boolean {
  return useVisibleNavGroups().some((group) => group.items.some((item) => item.value === section));
}
