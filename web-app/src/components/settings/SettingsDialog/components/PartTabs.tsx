import type { ReactNode } from "react";
import type { SettingsSection } from "@/components/settings/settingsRoute";
import { useSettingsRoute } from "@/components/settings/useSettingsRoute";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/shadcn/tabs";
import { useVisibleParts } from "../useVisibleNavGroups";
import { SectionLoading } from "./SectionLoading";

export interface PartTabsProps {
  section: SettingsSection;
  /** What each part draws, by part id. A part with no entry draws nothing. */
  render: Readonly<Record<string, () => ReactNode>>;
  /**
   * The part a linkable tab id belongs to, for an id that is a view of a part rather than a
   * part (People's `roles` is App access drawn by person). Defaults to the id itself.
   */
  partOf?: (tab: string) => string;
}

/**
 * A merged page drawn as tabs: one tab per part the viewer may see, the open one named in the
 * address (`/settings/organization/members/teams`), so a link, Back and refresh all keep it.
 *
 * Only the open tab is mounted. That is what lets a tab put its button in the page header
 * (`SectionActions`) as it did when it was a page of its own, and keeps a closed tab's
 * admin-only reads from firing.
 */
export function PartTabs({ section, render, partOf = (tab) => tab }: PartTabsProps) {
  const { tab: requested, setTab } = useSettingsRoute();
  const parts = useVisibleParts(section);

  if (parts.length === 0) return <SectionLoading />;

  const requestedPart = requested ? partOf(requested) : null;
  const active = parts.find((part) => part.id === requestedPart) ?? parts[0];

  if (parts.length === 1) return <>{render[active.id]?.()}</>;

  return (
    <Tabs value={active.id} onValueChange={(value) => setTab(value)} className='gap-5'>
      <TabsList className='w-fit max-w-full overflow-x-auto'>
        {parts.map((part) => (
          <TabsTrigger
            key={part.id}
            value={part.id}
            className='px-3 text-xs'
            data-testid={`settings-tab-${part.id}`}
          >
            {part.label}
          </TabsTrigger>
        ))}
      </TabsList>
      <TabsContent value={active.id} data-testid={`settings-part-${active.id}`}>
        {render[active.id]?.()}
      </TabsContent>
    </Tabs>
  );
}
