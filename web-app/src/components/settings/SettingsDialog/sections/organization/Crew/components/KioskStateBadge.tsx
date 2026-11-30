import { CheckIcon, ClockIcon, ProhibitIcon } from "@phosphor-icons/react";
import { Badge } from "@/components/ui/shadcn/badge";
import type { KioskState } from "@/libs/frontline";

/**
 * Bound is the state an admin wants, so it is the one that carries the
 * success tone. Waiting is neutral — nothing is wrong yet. Expired uses the
 * dialog's warning "needs attention"; revoked is deliberately flat.
 */
export function KioskStateBadge({ state }: { state: KioskState }) {
  switch (state) {
    case "bound":
      return (
        <Badge variant='success'>
          <CheckIcon className='h-3 w-3' />
          Bound
        </Badge>
      );
    case "waiting":
      return (
        <Badge variant='outline' className='gap-1 text-muted-foreground'>
          <ClockIcon className='h-3 w-3' />
          Waiting for the tablet
        </Badge>
      );
    case "expired":
      return (
        <Badge variant='warning'>
          <ClockIcon className='h-3 w-3' />
          Link expired
        </Badge>
      );
    case "revoked":
      return (
        <Badge variant='outline' className='gap-1 text-muted-foreground'>
          <ProhibitIcon className='h-3 w-3' />
          Revoked
        </Badge>
      );
  }
}
