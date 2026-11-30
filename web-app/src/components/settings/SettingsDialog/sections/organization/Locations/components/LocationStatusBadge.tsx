import { Badge } from "@/components/ui/shadcn/badge";
import type { LocationStatus } from "@/types/operatingGraph";
import { LOCATION_STATUS_LABELS } from "../utils";

/**
 * Open is the state an operator wants, so it carries the success tone.
 * Pre-launch is the dialog's warning "in progress"; launching is info, between
 * the two. Archived and terminated are deliberately flat — nothing to act on.
 */
export function LocationStatusBadge({ status }: { status: LocationStatus }) {
  const label = LOCATION_STATUS_LABELS[status];
  switch (status) {
    case "open":
      return <Badge variant='success'>{label}</Badge>;
    case "launching":
      return <Badge variant='info'>{label}</Badge>;
    case "pre_launch":
      return <Badge variant='warning'>{label}</Badge>;
    default:
      return (
        <Badge variant='outline' className='text-muted-foreground'>
          {label}
        </Badge>
      );
  }
}
