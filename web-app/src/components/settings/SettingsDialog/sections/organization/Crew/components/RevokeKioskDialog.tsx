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
import { useRevokeDevice } from "@/hooks/api/organizations";
import type { KioskDeviceRow } from "@/types/frontline";

/** The confirm before a kiosk is revoked. Open while `device` is set. */
export function RevokeKioskDialog({
  orgId,
  device,
  onClose
}: {
  orgId: string;
  device: KioskDeviceRow | null;
  onClose: () => void;
}) {
  const revokeDevice = useRevokeDevice();

  const handleRevoke = () => {
    if (!device) return;
    revokeDevice.mutate(
      { orgId, deviceId: device.id },
      {
        onSuccess: () => {
          toast.success(`Revoked ${device.name}`);
          onClose();
        },
        onError: () => toast.error("Couldn't revoke the kiosk")
      }
    );
  };

  return (
    <AlertDialog open={device !== null} onOpenChange={(open) => !open && onClose()}>
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>Revoke {device?.name}?</AlertDialogTitle>
          <AlertDialogDescription>
            Crew sign-in stops working on that tablet at once, and its enroll link with it. To bring
            it back, enroll it again as a new kiosk. (For a reinstalled app or a wiped tablet,
            re-enroll instead: the kiosk keeps its history.)
          </AlertDialogDescription>
        </AlertDialogHeader>
        <AlertDialogFooter>
          <AlertDialogCancel>Cancel</AlertDialogCancel>
          <AlertDialogAction
            className='bg-destructive text-destructive-foreground hover:bg-destructive/90'
            onClick={(e) => {
              e.preventDefault();
              handleRevoke();
            }}
            disabled={revokeDevice.isPending}
            data-testid='settings-crew-revoke-confirm'
          >
            {revokeDevice.isPending && <CircleNotchIcon className='h-4 w-4 animate-spin' />}
            Revoke
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}
