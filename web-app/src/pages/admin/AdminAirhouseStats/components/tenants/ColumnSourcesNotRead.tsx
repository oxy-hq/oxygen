import type { MonitorTenantsResponse } from "@/services/api/airhouseMonitor";
import { SourceNotRead } from "../SourceNotRead";

const COLUMN_SOURCES = [
  { key: "usage", what: "Stored, rows and files" },
  { key: "health", what: "Tier and backlog" },
  { key: "runs", what: "Maintenance columns" }
] as const;

/** One line for each source that did not answer, so the dashes in its columns are explained. */
export const ColumnSourcesNotRead = ({
  sources
}: {
  sources: MonitorTenantsResponse["sources"];
}) => (
  <>
    {COLUMN_SOURCES.filter(({ key }) => sources[key].state !== "ok").map(({ key, what }) => (
      <SourceNotRead key={key} id={`tenants-${key}`} what={what} source={sources[key]} />
    ))}
  </>
);
