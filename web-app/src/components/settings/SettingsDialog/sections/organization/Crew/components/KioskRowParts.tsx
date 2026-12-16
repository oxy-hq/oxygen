import {
  ArrowsClockwiseIcon,
  CircleNotchIcon,
  DevicesIcon,
  KeyIcon,
  QrCodeIcon
} from "@phosphor-icons/react";
import { Badge } from "@/components/ui/shadcn/badge";
import { Button } from "@/components/ui/shadcn/button";
import type { KioskState } from "@/libs/frontline";
import type { AppAccessSummary } from "@/types/appAccess";
import type { KioskDeviceRow } from "@/types/frontline";

/**
 * A kiosk's name, with a badge on the row that is this very browser — so an
 * admin looking at the list on the tablet (or on a phone that got enrolled by
 * mistake) can tell which row is the one in their hand — and one on a live
 * kiosk that holds its own key, the only kind that can sync with nobody signed
 * in.
 */
export function KioskName({
  device,
  thisBrowser
}: {
  device: KioskDeviceRow;
  thisBrowser: boolean;
}) {
  return (
    <div className='flex flex-wrap items-center gap-1.5'>
      <span className='font-medium text-md'>{device.name}</span>
      {thisBrowser && (
        <Badge
          variant='secondary'
          className='gap-1'
          data-testid={`settings-crew-kiosk-this-browser-${device.id}`}
        >
          <DevicesIcon className='h-3 w-3' />
          This browser
        </Badge>
      )}
      {device.key_bound_at && !device.revoked_at && (
        <Badge
          variant='outline'
          className='gap-1'
          title='Enrolled with a key held on the device: it can sync on its own, with nobody signed in.'
          data-testid={`settings-crew-kiosk-device-key-${device.id}`}
        >
          <KeyIcon className='h-3 w-3' />
          Device key
        </Badge>
      )}
    </div>
  );
}

/**
 * The link actions under a kiosk's state badge. Out of `KiosksPane`'s row, like
 * the other parts here, so the row stays under the complexity limits (`bca.toml`).
 */
export function KioskLinkActions({
  state,
  device,
  onReissue,
  reissueBusy,
  reissuingThis,
  onReenrol
}: {
  state: KioskState;
  device: KioskDeviceRow;
  onReissue: (device: KioskDeviceRow) => void;
  /** A new link is being made for some kiosk. */
  reissueBusy: boolean;
  /** ...and it is this one. */
  reissuingThis: boolean;
  onReenrol: (device: KioskDeviceRow) => void;
}) {
  // The link was shown once and only its hash is kept, so a lost one is
  // replaced — never for a bound kiosk.
  if (state === "waiting" || state === "expired") {
    return (
      <Button
        variant='link'
        size='sm'
        className='h-auto gap-1 p-0 text-xs'
        onClick={() => onReissue(device)}
        disabled={reissueBusy}
        data-testid={`settings-crew-kiosk-new-link-${device.id}`}
      >
        {reissuingThis ? (
          <CircleNotchIcon className='h-3 w-3 animate-spin' />
        ) : (
          <QrCodeIcon className='h-3 w-3' />
        )}
        New link
      </Button>
    );
  }
  // The same kiosk on a fresh install (an app reinstalled, a tablet wiped): a
  // link whose bind replaces the tablet holding it, so it asks first.
  if (state === "bound") {
    return (
      <Button
        variant='link'
        size='sm'
        className='h-auto gap-1 p-0 text-xs'
        onClick={() => onReenrol(device)}
        data-testid={`settings-crew-kiosk-reenrol-${device.id}`}
      >
        <ArrowsClockwiseIcon className='h-3 w-3' />
        Re-enroll
      </Button>
    );
  }
  return null;
}

/** Where a kiosk opens after sign-in: an app's name, a raw path, or the org home. */
export function KioskOpens({
  app,
  returnTo
}: {
  app: AppAccessSummary | undefined;
  returnTo: string | null | undefined;
}) {
  if (app) return <span className='text-md'>{app.name}</span>;
  if (returnTo) {
    return (
      <span
        className='block max-w-48 truncate font-mono text-muted-foreground text-xs'
        title={returnTo}
      >
        {returnTo}
      </span>
    );
  }
  return <span className='text-muted-foreground text-xs'>Organization home</span>;
}
