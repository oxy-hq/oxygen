import { useEffect, useState } from "react";
import { Badge } from "@/components/ui/shadcn/badge";
import { useAuth } from "@/contexts/AuthContext";

/**
 * The admin top bar's status cluster: which deployment you're operating (Local / Cloud)
 * and a live UTC clock. The mode is the system's neutral tag, not a status: neither mode
 * is good or bad, so it takes no tone. The clock is the console's body size
 * (`pages/admin/CLAUDE.md`, "Type scale") in the muted ink.
 */
export function SystemStatus() {
  const { authConfig } = useAuth();
  const env = authConfig.mode === "cloud" ? "Cloud" : "Local";

  return (
    <div className='@5xl:flex hidden items-center gap-3'>
      <Badge title={`Deployment mode: ${env}`} data-testid='admin-deployment-mode'>
        {env}
      </Badge>
      <UtcClock />
    </div>
  );
}

function UtcClock() {
  const [now, setNow] = useState(() => new Date());
  useEffect(() => {
    const id = window.setInterval(() => setNow(new Date()), 1000);
    return () => window.clearInterval(id);
  }, []);
  const hh = String(now.getUTCHours()).padStart(2, "0");
  const mm = String(now.getUTCMinutes()).padStart(2, "0");
  const ss = String(now.getUTCSeconds()).padStart(2, "0");
  return (
    <span className='text-muted-foreground text-xs tabular-nums' title='Current time (UTC)'>
      {hh}:{mm}:{ss} UTC
    </span>
  );
}
