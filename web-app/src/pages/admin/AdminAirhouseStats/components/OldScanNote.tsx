import type { MonitorSource } from "@/services/api/airhouseMonitor";
import { formatAge } from "../format";

/**
 * From this age the scan is said to be old. Airhouse keeps a scan for two minutes and
 * replaces it in about as long, so a page left open stays under this; a console nobody
 * had open is the case that goes over.
 */
export const OLD_SCAN_SECS = 300;

/** The scan's age in seconds when it is old enough to say so, else `null`. */
export function oldScanAge(source: MonitorSource | undefined): number | null {
  const age = source?.state === "ok" ? (source.age_secs ?? null) : null;
  return age !== null && age >= OLD_SCAN_SECS ? age : null;
}

/**
 * Says that the tiers and the backlog come from an earlier scan, and how old it is.
 * Airhouse answers with its last scan while it scans again, so without this line old
 * numbers would read as current. Nothing when the scan is recent.
 */
export const OldScanNote = ({
  id,
  source
}: {
  /** Keys the test id. */
  id: string;
  source: MonitorSource | undefined;
}) => {
  const age = oldScanAge(source);
  if (age === null) return null;
  return (
    <p
      className='text-muted-foreground text-xs'
      data-testid={`admin-airhouse-monitor-${id}-old-scan`}
    >
      Tier and backlog are from a scan {formatAge(age)} ago. The page shows the next scan when
      Airhouse finishes it.
    </p>
  );
};
