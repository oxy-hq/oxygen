import { XIcon } from "@phosphor-icons/react";
import { Button } from "@/components/ui/shadcn/button";
import { AdminSelect, type AdminSelectOption } from "@/pages/admin/components/AdminSelect";
import type { ReplayFacet, ReplayFacets, ReplayFilters } from "@/services/api/appReplays";
import { NO_REPLAY_FILTERS } from "@/services/api/appReplays";
import type { VersionOf } from "./buildVersion";

const DEVICE_LABEL: Record<string, string> = { phone: "Phone", tablet: "Tablet", desk: "Desk" };

type Picker = {
  key: keyof ReplayFilters;
  any: string;
  label: string;
  facets: ReplayFacet[];
  /** How a value reads in the picker. */
  name: (facet: ReplayFacet) => string;
  mono?: boolean;
};

/** The pickers worth showing: one per facet the window has values for. */
function pickers(facets: ReplayFacets, versionOf: VersionOf): Picker[] {
  const all: Picker[] = [
    {
      key: "userId",
      any: "Anyone",
      label: "Person",
      facets: facets.people,
      // The server labels a person by email, else by name; with neither, the start of
      // their id tells two of them apart, as the list does (`personLabel`).
      name: (f) => f.label || `No email · ${f.value.slice(0, 8)}`
    },
    {
      key: "path",
      any: "Any screen",
      label: "Screen",
      facets: facets.screens,
      name: (f) => f.value,
      mono: true
    },
    {
      key: "device",
      any: "Any device",
      label: "Device",
      facets: facets.devices,
      name: (f) => DEVICE_LABEL[f.value] ?? f.value
    },
    {
      key: "buildId",
      any: "Any version",
      label: "Version",
      facets: facets.versions,
      name: (f) => versionOf(f.value) ?? f.value,
      mono: true
    },
    {
      key: "tag",
      any: "Any tag",
      label: "Tag",
      facets: facets.tags,
      name: (f) => f.value,
      mono: true
    }
  ];
  return all.filter((p) => p.facets.length > 0);
}

const optionsOf = (p: Picker): AdminSelectOption[] => [
  { value: "", label: p.any },
  ...p.facets.map((f) => ({ value: f.value, label: `${p.name(f)} · ${f.sessions}` }))
];

/**
 * Narrow the session list: who, which screen they reached, on what device, which
 * version of the app, and what the app tagged the session with. Each picker lists
 * what the window recorded, with how many sessions have it, and only pickers with
 * something to pick are shown. The server narrows before the list is capped, so a
 * person's sessions are all there even in a busy week.
 */
export const RecordingFilters = ({
  facets,
  value,
  onChange,
  versionOf
}: {
  facets: ReplayFacets;
  value: ReplayFilters;
  onChange: (filters: ReplayFilters) => void;
  versionOf: VersionOf;
}) => {
  const shown = pickers(facets, versionOf);
  const narrowed = Object.values(value).some(Boolean);
  if (shown.length === 0) return null;
  return (
    <div
      className='flex flex-wrap items-center gap-2 border-border/60 border-b px-3 py-2'
      data-testid='admin-app-sessions-filters'
    >
      {shown.map((p) => (
        <AdminSelect
          key={p.key}
          value={value[p.key]}
          onChange={(v) => onChange({ ...value, [p.key]: v })}
          options={optionsOf(p)}
          label={p.label}
          mono={p.mono && value[p.key] !== ""}
          className='max-w-56'
          testId={`admin-app-sessions-filter-${p.key}`}
        />
      ))}
      {narrowed ? (
        <Button
          variant='ghost'
          size='sm'
          className='h-7 gap-1 px-2 text-xs'
          onClick={() => onChange(NO_REPLAY_FILTERS)}
          data-testid='admin-app-sessions-filters-clear'
        >
          <XIcon className='size-3' aria-hidden />
          Clear
        </Button>
      ) : null}
    </div>
  );
};
