import { useSettingsRoute } from "@/components/settings/useSettingsRoute";
import { segment, segmentOff, segmentOn, segmentRow } from "@/components/ui/reference/tokens";
import { cn } from "@/libs/shadcn/utils";
import type { Organization, OrgRole } from "@/types/organization";
import OrgAppAccess from "../../sections/organization/AppAccess";
import OrgRoles from "../../sections/organization/Roles";

const VIEWS = [
  { tab: "app_access", label: "By app" },
  { tab: "roles", label: "By person" }
] as const;

/**
 * People → App access, drawn by app (who can open each one) or by person (everyone's role on
 * every app: what was the Roles page). The view is the tab id in the address — `app_access` or
 * `roles` — so the old Roles link still opens the grid.
 */
export function AppAccessViews({ org, viewerRole }: { org: Organization; viewerRole: OrgRole }) {
  const { tab, setTab } = useSettingsRoute();
  const byPerson = tab === "roles";

  return (
    <div className='flex min-w-0 flex-col gap-4'>
      <fieldset className={cn(segmentRow, "m-0 min-w-0 p-0")} aria-label='Show'>
        {VIEWS.map((view) => {
          const on = (view.tab === "roles") === byPerson;
          return (
            <button
              key={view.tab}
              type='button'
              aria-pressed={on}
              onClick={() => setTab(view.tab)}
              className={cn(segment, on ? segmentOn : segmentOff)}
              data-testid={`app-access-view-${view.tab === "roles" ? "person" : "app"}`}
            >
              {view.label}
            </button>
          );
        })}
      </fieldset>
      {byPerson ? (
        <OrgRoles org={org} viewerRole={viewerRole} />
      ) : (
        <OrgAppAccess org={org} viewerRole={viewerRole} />
      )}
    </div>
  );
}
