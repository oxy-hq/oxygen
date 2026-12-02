import {
  Sheet,
  SheetContent,
  SheetDescription,
  SheetHeader,
  SheetTitle
} from "@/components/ui/shadcn/sheet";
import { useCompileDetail } from "@/hooks/api/compiles";
import { CompileDetailBody } from "./CompileDetailBody";
import { StatusBadge } from "./StatusBadge";

/**
 * Per-revision compile detail in a Sheet, for the overview's flat timeline, where a row
 * has no column to open into. Polling pauses while closed.
 */
export function CompileDetailSheet({
  revisionId,
  open,
  onOpenChange
}: {
  revisionId: string;
  open: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  const { data, isPending } = useCompileDetail(revisionId, { paused: !open });

  return (
    <Sheet open={open} onOpenChange={onOpenChange}>
      <SheetContent className='w-full gap-0 overflow-y-auto sm:max-w-lg'>
        <SheetHeader>
          <SheetTitle className='flex items-center gap-2'>
            Compile detail
            {data ? <StatusBadge status={data.status} /> : null}
          </SheetTitle>
          <SheetDescription>
            {data
              ? `${data.file_count_compiled} compiled · ${data.file_count_failed} failed · ${data.file_count_seen} seen`
              : "Loading…"}
          </SheetDescription>
        </SheetHeader>
        <CompileDetailBody data={data} isPending={isPending} className='px-4 pb-6' />
      </SheetContent>
    </Sheet>
  );
}
