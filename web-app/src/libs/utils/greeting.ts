/**
 * The hour of `now` in `timeZone`, 0–23. Without a zone, or with one `Intl` does
 * not know, the browser's own hour.
 */
function hourIn(now: Date, timeZone?: string): number {
  if (!timeZone) return now.getHours();
  try {
    const hour = new Intl.DateTimeFormat("en-US", { timeZone, hour: "numeric", hourCycle: "h23" })
      .formatToParts(now)
      .find((p) => p.type === "hour")?.value;
    return hour === undefined ? now.getHours() : Number(hour) % 24;
  } catch {
    return now.getHours();
  }
}

/**
 * "Good morning" / "Good afternoon" / "Good evening" for the hour of `now` in
 * `timeZone`. The one greeting every page uses (home, chat), so two pages open at
 * the same moment never disagree: pass the workspace's zone (`useWorkspaceTimezone`)
 * and it agrees with the top bar's clock rather than with the viewer's laptop.
 */
export function getGreeting(now: Date = new Date(), timeZone?: string): string {
  const hour = hourIn(now, timeZone);
  if (hour < 12) return "Good morning";
  if (hour < 18) return "Good afternoon";
  return "Good evening";
}
