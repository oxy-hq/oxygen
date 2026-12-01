import {
  Button,
  Chip,
  EmptyState,
  matchesQuery,
  type PanelColumn,
  PanelTable,
  SearchField,
  SidePanel,
  Stat,
  StatGrid,
  XIcon
} from "@oxy-hq/sdk/ui";
import { useMemo, useRef, useState } from "react";
import type { Person, Roster } from "./api";
import { Avatar } from "./Avatar";
import { day, jobText, list, STATUS_LABEL, STATUS_TONE } from "./format";
import { MapPinIcon } from "./icons";
import { PersonRecord } from "./Record";

/** The view, in words, under the title. */
function lead(roster: Roster): string {
  if (roster.view === "company") return "Everyone in your organization. You can change any record.";
  if (roster.everywhere) return "Everyone, at every location. You can look; HR makes changes.";
  return `Your team at ${list(roster.places.map((p) => p.name))}. You can look; HR makes changes.`;
}

/** HR and managers: the people they reach, a figure strip, a table, and a record panel. */
export function Directory({ roster, onChanged }: { roster: Roster; onChanged: () => void }) {
  const [query, setQuery] = useState("");
  const [place, setPlace] = useState("");
  const [open, setOpen] = useState<string | null>(null);
  const search = useRef<HTMLInputElement>(null);

  const people = useMemo(
    () => [...roster.people].sort((a, b) => a.name.localeCompare(b.name)),
    [roster.people]
  );
  const shown = people.filter(
    (p) =>
      matchesQuery([p.name, p.employee_number, ...p.jobs.map(jobText)], query) &&
      (!place || p.jobs.some((j) => j.location_id === place))
  );
  const opened = people.find((p) => p.id === open) ?? null;

  return (
    <>
      <header className='people-head'>
        <h1 className='people-title'>People</h1>
        <p className='people-lead'>{lead(roster)}</p>
      </header>

      <Figures roster={roster} />

      <div className='people-toolbar' role='search'>
        <SearchField
          ref={search}
          value={query}
          onChange={setQuery}
          label='Search by name, number or job'
          className='people-search'
        />
        {roster.places.length > 1 && (
          <label className='people-place'>
            <MapPinIcon aria-hidden className='people-place__icon' />
            <span className='sr-only'>Location</span>
            <select value={place} onChange={(e) => setPlace(e.target.value)}>
              <option value=''>
                {roster.view === "team" && !roster.everywhere ? "All my locations" : "All locations"}
              </option>
              {roster.places.map((p) => (
                <option key={p.id} value={p.id}>
                  {p.name}
                </option>
              ))}
            </select>
          </label>
        )}
        <span className='people-count'>
          {shown.length === people.length ? `${people.length} people` : `${shown.length} of ${people.length}`}
        </span>
      </div>

      {shown.length === 0 ? (
        <EmptyState
          query={query || undefined}
          title={query ? undefined : "Nobody here yet"}
          onClear={query ? () => setQuery("") : undefined}
          searchRef={search}
        >
          {query ? null : "People appear once they are members of your organization."}
        </EmptyState>
      ) : (
        <PanelTable
          label='People'
          columns={columns(roster.me)}
          rows={shown}
          rowKey={(p) => p.id}
          onRowOpen={(p) => setOpen(p.id)}
          isSelected={(p) => p.id === open}
          phoneCard={{ title: 0, aside: 2, subtitle: (p) => p.jobs.map(jobText).join(", ") }}
        />
      )}

      <SidePanel open={opened !== null} label={opened ? `${opened.name}'s record` : "Record"} width='38rem' className='people-panel' onClose={() => setOpen(null)}>
        {opened && (
          <>
            <div className='people-panel-close'>
              <Button variant='text' iconOnly icon={<XIcon />} aria-label='Close' onClick={() => setOpen(null)} />
            </div>
            <PersonRecord key={opened.id} userId={opened.id} me={roster.me} onChanged={onChanged} />
          </>
        )}
      </SidePanel>
    </>
  );
}

function Figures({ roster }: { roster: Roster }) {
  const count = (status: Person["status"]) => roster.people.filter((p) => p.status === status).length;
  return (
    <StatGrid className='people-figures'>
      <Stat boxed valueAt='top' label='People' value={roster.people.length} />
      <Stat boxed valueAt='top' label='Active' value={count("active")} />
      <Stat boxed valueAt='top' label='Starting' value={count("starting")} sub='Start date ahead' />
      <Stat boxed valueAt='top' label='Leaving' value={count("leaving")} sub='Last day set' />
      {roster.view === "company" && (
        <Stat
          boxed
          valueAt='top'
          label='No record'
          value={count("no_record")}
          sub='Members with no employment yet'
        />
      )}
    </StatGrid>
  );
}

function columns(me: string): PanelColumn<Person>[] {
  return [
    {
      header: "Name",
      cell: (p) => (
        <span className='people-name'>
          <Avatar name={p.name} seed={p.id} />
          <span className='people-name__text'>
            <span className='people-name__line'>
              {p.name}
              {p.id === me && <Chip>You</Chip>}
            </span>
            <span className='people-sub'>{p.employee_number ? `#${p.employee_number}` : "No employee number"}</span>
          </span>
        </span>
      )
    },
    {
      header: "Job",
      cell: (p) =>
        p.jobs.length ? (
          <span className='people-jobs'>
            {p.jobs.map((j) => (
              <span key={`${j.position}-${j.location_id}`}>
                {j.position}
                {j.location && <span className='people-sub'> · {j.location}</span>}
              </span>
            ))}
          </span>
        ) : (
          <span className='people-sub'>No position</span>
        )
    },
    {
      header: "Status",
      cell: (p) => <Chip tone={STATUS_TONE[p.status]}>{STATUS_LABEL[p.status]}</Chip>
    },
    { header: "Type", cell: (p) => p.type ?? <span className='people-sub'>—</span> },
    { header: "Started", align: "right", cell: (p) => day(p.started_on) }
  ];
}
