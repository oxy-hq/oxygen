import { LockIcon, ProhibitIcon } from "@phosphor-icons/react";
import { Badge } from "@/components/ui/shadcn/badge";
import type { WorkerStanding } from "../utils";

/**
 * Active is the quiet default; only the two states an admin should act on
 * carry colour. The warning tone is the one Members uses for an expired
 * invitation, so "needs attention" reads the same across the dialog.
 */
export function WorkerStatusBadge({ standing }: { standing: WorkerStanding }) {
  if (standing === "suspended") {
    return (
      <Badge variant='error'>
        <ProhibitIcon className='h-3 w-3' />
        Suspended
      </Badge>
    );
  }
  if (standing === "locked") {
    return (
      <Badge variant='warning'>
        <LockIcon className='h-3 w-3' />
        Locked
      </Badge>
    );
  }
  return (
    <Badge variant='outline' className='text-muted-foreground'>
      Active
    </Badge>
  );
}
