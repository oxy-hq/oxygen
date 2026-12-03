import { useEffect, useState } from "react";
import { VersionBadge } from "@/components/settings/SettingsDialog/components/VersionBadge";
import { Badge } from "@/components/ui/shadcn/badge";
import { useAuth } from "@/contexts/AuthContext";

/**
 * The admin top bar's deployment cluster: which deployment you're operating (Local /
 * Cloud), a UTC clock, and the build (the one-glance "which oxy build am I on?" answer
 * when triaging staging vs prod). One group with no rules between its parts: they all
 * answer "where am I operating?", and three separators for three words was most of the
 * bar's noise. The mode is the system's neutral tag, not a status: neither mode is good
 * or bad, so it takes no tone.
 *
 * Sheds by the top bar's width (`@container` on `AdminTopbar`): the clock first (below
 * 72rem), then the mode (64rem), then the build (48rem).
 */
export function SystemStatus() {
  const { authConfig } = useAuth();
  const env = authConfig.mode === "cloud" ? "Cloud" : "Local";

  return (
    <div className='@3xl:flex hidden items-center gap-2' data-testid='admin-system-status'>
      <Badge
        title={`Deployment mode: ${env}`}
        className='@5xl:inline-flex hidden'
        data-testid='admin-deployment-mode'
      >
        {env}
      </Badge>
      <UtcClock />
      <VersionBadge />
    </div>
  );
}

/** Minutes, not seconds: nobody reads a second hand here, and a ticking one drew the eye
 *  to the one thing in the bar that never needs attention. */
function UtcClock() {
  const [now, setNow] = useState(() => new Date());
  useEffect(() => {
    let id: number;
    // Wake on the minute boundary, not every second.
    const schedule = () => {
      const next = new Date();
      id = window.setTimeout(
        () => {
          setNow(new Date());
          schedule();
        },
        60_000 - (next.getUTCSeconds() * 1000 + next.getUTCMilliseconds())
      );
    };
    schedule();
    return () => window.clearTimeout(id);
  }, []);
  const hh = String(now.getUTCHours()).padStart(2, "0");
  const mm = String(now.getUTCMinutes()).padStart(2, "0");
  return (
    <span
      className='@6xl:inline hidden text-muted-foreground text-xs tabular-nums'
      title='Current time (UTC)'
      data-testid='admin-utc-clock'
    >
      {hh}:{mm} UTC
    </span>
  );
}
