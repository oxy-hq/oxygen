import { type ReactNode, useEffect } from "react";
import type { SettingsSection } from "@/components/settings/settingsRoute";
import { useSettingsRoute } from "@/components/settings/useSettingsRoute";
import { useVisibleParts } from "../useVisibleNavGroups";
import { SectionLoading } from "./SectionLoading";

export interface PartStackProps {
  section: SettingsSection;
  /** What each part draws, by part id. A part with no entry draws nothing. */
  render: Readonly<Record<string, () => ReactNode>>;
}

/** The element id of one block, for the scroll a link asks for. */
const anchorOf = (id: string) => `settings-part-${id}`;

/**
 * A merged page drawn as blocks, one under the other: for parts small enough that a tab bar
 * would cost more clicks than it saves (Data's three connection panels, Integrations' cards).
 *
 * A link naming a part (`/settings/workspace/airhouse/app_database`, which is where the old
 * App database page now redirects) scrolls to it once it is drawn.
 */
export function PartStack({ section, render }: PartStackProps) {
  const { tab: requested } = useSettingsRoute();
  const parts = useVisibleParts(section);
  const ready = parts.some((part) => part.id === requested);

  useEffect(() => {
    if (!requested || !ready) return;
    // A frame later, because the page's own arrival effect (`useArriveAtSection`) runs after
    // this one — a parent's effects follow its children's — and scrolls the pane to the top.
    const frame = requestAnimationFrame(() =>
      document.getElementById(anchorOf(requested))?.scrollIntoView({ block: "start" })
    );
    return () => cancelAnimationFrame(frame);
  }, [requested, ready]);

  if (parts.length === 0) return <SectionLoading />;

  return (
    <div className='flex flex-col gap-10'>
      {parts.map((part) => (
        <section
          key={part.id}
          id={anchorOf(part.id)}
          aria-label={part.label}
          className='flex scroll-mt-4 flex-col gap-4'
          data-testid={anchorOf(part.id)}
        >
          {part.label && <h3 className='font-medium text-base'>{part.label}</h3>}
          {render[part.id]?.()}
        </section>
      ))}
    </div>
  );
}
