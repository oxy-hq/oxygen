import { Input } from "@/components/ui/shadcn/input";
import { Label } from "@/components/ui/shadcn/label";
import { Switch } from "@/components/ui/shadcn/switch";
import type { AuditUrlState } from "../auditQuery";
import type { AuditUrlKey } from "../useAuditUrl";

/**
 * Which days, and whether the platform's own writes are shown: the two controls that decide
 * how far back a page of the log reaches. Both live in the URL.
 */
export function AuditWindowControls({
  url,
  setParam
}: {
  url: AuditUrlState;
  setParam: (key: AuditUrlKey, value: string | null) => void;
}) {
  return (
    <>
      <span className='flex items-center gap-1.5 text-muted-foreground text-xs'>
        From
        <Input
          type='date'
          aria-label='From'
          title='From this day'
          value={url.since ?? ""}
          max={url.until ?? undefined}
          onChange={(e) => setParam("since", e.target.value || null)}
          className='w-36'
          data-testid='admin-audit-since'
        />
        to
        <Input
          type='date'
          aria-label='To'
          title='To this day, inclusive'
          value={url.until ?? ""}
          min={url.since ?? undefined}
          onChange={(e) => setParam("until", e.target.value || null)}
          className='w-36'
          data-testid='admin-audit-until'
        />
      </span>
      <div className='flex items-center gap-1.5'>
        <Switch
          id='admin-audit-system'
          checked={url.showSystem}
          onCheckedChange={(on) => setParam("system", on ? "1" : null)}
          data-testid='admin-audit-system'
        />
        <Label htmlFor='admin-audit-system' className='font-normal text-xs'>
          System actors
        </Label>
      </div>
    </>
  );
}
