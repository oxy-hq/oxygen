import { CircleNotchIcon } from "@phosphor-icons/react";
import { toast } from "sonner";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle
} from "@/components/ui/shadcn/alert-dialog";
import { useReenrolDevice } from "@/hooks/api/organizations";
import type { CreatedKioskDevice, KioskDeviceRow } from "@/types/frontline";

/**
 * The confirm before a bound kiosk gets a re-enrol link: the same kiosk on a
 * reinstalled app or a wiped tablet. Whoever opens the link takes the kiosk
 * over from the tablet holding it, so nothing is issued until the admin says
 * so. Open while `device` is set; the link goes to `onCreated`, which shows it.
 */
export function ReenrolKioskDialog({
  orgId,
  device,
  onClose,
  onCreated
}: {
  orgId: string;
  device: KioskDeviceRow | null;
  onClose: () => void;
  onCreated: (link: CreatedKioskDevice) => void;
}) {
  const reenrol = useReenrolDevice();

  const handleReenrol = () => {
    if (!device) return;
    reenrol.mutate(
      { orgId, deviceId: device.id },
      {
        onSuccess: (link) => {
          onClose();
          onCreated(link);
        },
        onError: () => toast.error(`Couldn't make a re-enroll link for ${device.name}`)
      }
    );
  };

  return (
    <AlertDialog open={device !== null} onOpenChange={(open) => !open && onClose()}>
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>Re-enroll {device?.name}?</AlertDialogTitle>
          <AlertDialogDescription>
            For the same kiosk on a reinstalled app or a wiped tablet. You get a new one-time link;
            the tablet holding this kiosk keeps working until the link is used, then stops at once.
            The kiosk keeps its name, location and history.
          </AlertDialogDescription>
        </AlertDialogHeader>
        <AlertDialogFooter>
          <AlertDialogCancel>Cancel</AlertDialogCancel>
          <AlertDialogAction
            onClick={(e) => {
              e.preventDefault();
              handleReenrol();
            }}
            disabled={reenrol.isPending}
            data-testid='settings-crew-reenrol-confirm'
          >
            {reenrol.isPending && <CircleNotchIcon className='h-4 w-4 animate-spin' />}
            Make link
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}
