import type { ReactNode } from "react";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogTitle
} from "@/components/ui/shadcn/dialog";

/**
 * A session watched in a dialog that fills the window: the player is the thing being
 * looked at, and inside the page it shared the width with the list and the panels
 * beside it, so a recorded page played at half its size. Closing it (the close button,
 * Escape, or a click outside) is the same as stopping: `onClose`.
 */
export const SessionDialog = ({
  open,
  title,
  description,
  onClose,
  testId,
  children
}: {
  open: boolean;
  title: string;
  description: string;
  onClose: () => void;
  testId: string;
  children: ReactNode;
}) => (
  <Dialog
    open={open}
    onOpenChange={(next) => {
      if (!next) onClose();
    }}
  >
    <DialogContent
      className='flex h-[calc(100dvh-2rem)] w-[calc(100vw-2rem)] max-w-none flex-col gap-0 overflow-hidden bg-background p-0 sm:max-w-none'
      data-testid={testId}
    >
      <div className='flex h-12 shrink-0 items-center border-border/60 border-b pr-12 pl-4'>
        <DialogTitle className='font-semibold text-sm'>{title}</DialogTitle>
        <DialogDescription className='sr-only'>{description}</DialogDescription>
      </div>
      <div className='min-h-0 flex-1 overflow-y-auto p-3'>{children}</div>
    </DialogContent>
  </Dialog>
);
