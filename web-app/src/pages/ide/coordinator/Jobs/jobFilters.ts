import type { Schedule } from "@/types/schedule";
import { isSystemDaemonSchedule, targetKindToJobType } from "../components/constants";
import type { JobFilters } from "./components/JobsFilterBar";

/** The catalog's schedules: a system daemon job (pre-aggregation) only while System is on,
 *  as the Runs page shows its runs. */
export const shownSchedules = (all: Schedule[], includeSystem: boolean): Schedule[] =>
  includeSystem ? all : all.filter((s) => !isSystemDaemonSchedule(s));

/** Whether a schedule passes the type, state, health and search filters. */
export function matchesJobFilters(s: Schedule, f: JobFilters): boolean {
  const q = f.search.trim().toLowerCase();
  if (f.type !== "all" && targetKindToJobType(s.target_kind) !== f.type) return false;
  if (f.state === "enabled" && !s.enabled) return false;
  if (f.state === "disabled" && s.enabled) return false;
  if (f.health === "error" && !s.last_error) return false;
  if (f.health === "healthy" && s.last_error) return false;
  return !q || s.name.toLowerCase().includes(q) || s.target_ref.toLowerCase().includes(q);
}
