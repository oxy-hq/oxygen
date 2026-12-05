/** Binary units, as the object store states sizes. */
export function formatBytes(bytes: number): string {
  const units = ["B", "KiB", "MiB", "GiB", "TiB", "PiB"];
  let value = Math.abs(bytes);
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return unit === 0 ? `${Math.round(value)} B` : `${value.toFixed(1)} ${units[unit]}`;
}

/** "45 ms", "8.3 s", "8 min 16 s", "3 h 5 min", "2 d 4 h". */
export function formatDuration(ms: number): string {
  if (ms < 1000) return `${Math.round(ms)} ms`;
  const secs = ms / 1000;
  if (secs < 60) return `${secs.toFixed(1)} s`;
  const whole = Math.floor(secs);
  if (whole < 3600) return `${Math.floor(whole / 60)} min ${whole % 60} s`;
  if (whole < 86_400) return `${Math.floor(whole / 3600)} h ${Math.floor((whole % 3600) / 60)} min`;
  return `${Math.floor(whole / 86_400)} d ${Math.floor((whole % 86_400) / 3600)} h`;
}

/** "07:01:39 UTC": when the server read Airhouse, on the clock the top bar shows. */
export function readAt(iso: string): string {
  const d = new Date(iso);
  return Number.isNaN(d.getTime()) ? iso : `${d.toISOString().slice(11, 19)} UTC`;
}

/** The workspace a tenant belongs to, or its Airhouse id when Oxy has no row for it. */
export function tenantName(t: {
  workspace_name: string | null;
  org_name: string | null;
  tenant_id: string;
}): string {
  if (!t.workspace_name) return t.tenant_id;
  return t.org_name ? `${t.org_name} / ${t.workspace_name}` : t.workspace_name;
}

/** "4m", "45s", "2h": a duration short enough to sit in a tag. */
export function shortDuration(ms: number): string {
  const secs = Math.floor(ms / 1000);
  if (secs < 60) return `${secs}s`;
  const mins = Math.floor(secs / 60);
  return mins < 60 ? `${mins}m` : `${Math.floor(mins / 60)}h`;
}

/** "8 min", "3 h", "2 d": how long ago, to the unit a reader acts on. */
export function formatAge(secs: number): string {
  if (secs < 3600) return `${Math.max(Math.floor(secs / 60), 1)} min`;
  if (secs < 86_400) return `${Math.floor(secs / 3600)} h`;
  return `${Math.floor(secs / 86_400)} d`;
}

/** "12.4" below a hundred, whole numbers above. */
export function formatRate(perMinute: number): string {
  return perMinute < 100 ? perMinute.toFixed(1) : String(Math.round(perMinute));
}

/** A share between 0 and 1 as "0.2%", "12%". */
export function formatPercent(ratio: number): string {
  const percent = ratio * 100;
  if (percent === 0) return "0%";
  return percent < 10 ? `${percent.toFixed(1)}%` : `${Math.round(percent)}%`;
}

/** Why a source did not answer, in the words the page prints after "not read.". */
export function sourceReason(source: { state: string; reason: string | null }): string {
  if (source.reason) return source.reason;
  if (source.state === "unsupported") return "This Airhouse predates the monitoring API.";
  if (source.state === "not_configured") return "Not configured on this deployment.";
  if (source.state === "pending") return "Still being read.";
  return "No answer.";
}
