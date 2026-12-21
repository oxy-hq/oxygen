import type { ReactNode } from "react";
import type { SettingsSection } from "@/components/settings/settingsRoute";
import type { Organization, OrgRole } from "@/types/organization";
import type { Workspace } from "@/types/workspace";
import DataPage from "../pages/Data";
import IntegrationsPage from "../pages/Integrations";
import LocationsCrewPage from "../pages/LocationsCrew";
import PeoplePage from "../pages/People";
import PreferencesPage from "../pages/Preferences";
import ApiTokens from "../sections/organization/ApiAccess";
import General from "../sections/organization/General";
import Secrets from "../sections/organization/Secrets";
import ActivityLogs from "../sections/workspace/ActivityLogs";
import OxyAccess from "../sections/workspace/OxyAccess";
import Previews from "../sections/workspace/Previews";
import { SectionLoading } from "./SectionLoading";

export type ActiveSectionProps = {
  activeSection: SettingsSection;
  org: Organization | null;
  role: OrgRole | null;
  workspace: Workspace | null;
  close: () => void;
};

/**
 * Renders whichever settings page matches `activeSection`. Shared between
 * the mobile and desktop layouts so section selection logic lives in one place.
 *
 * **The nav is the gate.** `activeSection` is always one of the items
 * `visibleNavGroups` produced, so a page the caller may not reach can never
 * become active, and a merged page draws only the parts the caller clears
 * (`PartTabs`, `PartStack`). Nothing here re-derives authority — a second
 * check against a *different* role is what hid Secrets from workspace admins
 * who were only org members.
 *
 * A section's own `Can*` wrapper is defence-in-depth on top of that, not the
 * primary gate. Anything added below inherits the nav gate — give it a
 * `requires` entry in `nav.ts`.
 *
 * **What it draws while loading.** On a cold load the org and the workspace
 * arrive after the address is read. A page that needs one draws a spinner until
 * it lands, never nothing: a blank pane reads as broken.
 */
type Loaded = { org: Organization; role: OrgRole; workspace: Workspace };
type Page = {
  /** What must have loaded before the page can draw; until then, a spinner. */
  needs: ReadonlyArray<"org" | "workspace">;
  draw: (ctx: Loaded, props: ActiveSectionProps) => ReactNode;
};

// `needs` lets `draw` read what it lists as loaded; anything else may still be null.
const PAGES: Record<SettingsSection, Page> = {
  "account.notifications": { needs: [], draw: () => <PreferencesPage /> },
  "workspace.activity_logs": { needs: ["workspace"], draw: () => <ActivityLogs /> },
  "organization.general": {
    needs: ["org"],
    draw: ({ org }, { workspace, close }) => (
      // Oxy staff access needs the workspace: the lock is stored on it. An org with none
      // has no apps for staff to open, so there is nothing to lock yet.
      <General org={org} onClose={close} outsideAccess={workspace && <OxyAccess />} />
    )
  },
  "organization.members": {
    needs: ["org"],
    draw: ({ org, role }) => <PeoplePage org={org} viewerRole={role} />
  },
  "organization.locations": {
    needs: ["org"],
    draw: ({ org, role }) => <LocationsCrewPage org={org} viewerRole={role} />
  },
  "workspace.airhouse": { needs: ["workspace"], draw: () => <DataPage /> },
  "organization.integration": {
    needs: [],
    draw: (_, { org, role }) => <IntegrationsPage org={org && role ? org : null} />
  },
  // Local mode lists Secrets too, and has no org: the workspace is what it needs.
  "organization.secrets": { needs: ["workspace"], draw: () => <Secrets /> },
  // No org needed: with none loaded the page shows the viewer's own tokens only.
  "organization.api_tokens": {
    needs: [],
    draw: (_, { org, role }) => (
      <ApiTokens org={org && role ? org : null} viewerRole={org ? role : null} />
    )
  },
  "workspace.previews": {
    needs: ["workspace"],
    draw: ({ workspace }, { close }) => <Previews workspace={workspace} onOpened={close} />
  }
};

export function ActiveSection(props: ActiveSectionProps) {
  const { activeSection, org, role, workspace } = props;
  const page = PAGES[activeSection];
  const loaded = page.needs.every((need) => (need === "org" ? !!org && !!role : !!workspace));
  // Safe: `loaded` checked every value this page's `draw` reads without a null check.
  return loaded ? page.draw({ org, role, workspace } as Loaded, props) : <SectionLoading />;
}
