import { ArrowClockwiseIcon, InfoIcon } from "@phosphor-icons/react";
import { Button } from "@/components/ui/shadcn/button";
import { Spinner } from "@/components/ui/shadcn/spinner";
import { cn } from "@/libs/shadcn/utils";
import { timeAgo } from "@/libs/utils/date";
import { ADMIN_TONE } from "@/pages/admin/components/adminTone";
import type { InsightNote } from "@/services/api/appInsightsAi";
import { coverageLine, coverageOf, digestHoursOf, hoursPhrase, reasonOf } from "./insightNotes";

/**
 * Who wrote a note and when, said quietly under it; for a digest, the window it covers
 * first, since the panel's picker may have moved since it was written.
 */
export const NoteMeta = ({ note }: { note: InsightNote }) => {
  const hours = note.kind === "digest" ? digestHoursOf(note.key) : null;
  return (
    <p className='text-[11px] text-muted-foreground' data-testid='admin-app-insight-meta'>
      {hours ? (
        <span data-testid='admin-app-insight-window'>Over the last {hoursPhrase(hours)} · </span>
      ) : null}
      {note.model ? `Written by ${note.model}` : "Written"}{" "}
      <span title={new Date(note.createdAt).toLocaleString()}>{timeAgo(note.createdAt)}</span>
    </p>
  );
};

/**
 * What a digest or an answer was drawn from: the server reads only the window's newest
 * sessions, and browser errors over their own span. Nothing for a note that does not say.
 */
export const NoteCoverage = ({ note }: { note: InsightNote }) => {
  const coverage = coverageOf(note.body);
  if (!coverage) return null;
  return (
    <p className='text-[11px] text-muted-foreground' data-testid='admin-app-insight-coverage'>
      {coverageLine(coverage)}
    </p>
  );
};

/** A note that was not written, and why, in the server's words. */
export const NoteNotWritten = ({ note }: { note: InsightNote }) => (
  <div
    className={cn(
      "flex items-start gap-1.5 border border-status-warning/30 px-3 py-2 text-xs",
      ADMIN_TONE.warn.bg
    )}
    data-testid='admin-app-insight-not-written'
  >
    <InfoIcon className={cn("mt-0.5 size-3 shrink-0", ADMIN_TONE.warn.text)} aria-hidden />
    <span>
      {note.status === "skipped" ? "Not written: " : "Could not be written: "}
      {reasonOf(note)}
    </span>
  </div>
);

/** Where an asked-for note stands: being written, late, or the same one asked before. */
export const WritingState = ({
  writing,
  late,
  repeated,
  onCheck
}: {
  writing: boolean;
  late: boolean;
  repeated?: boolean;
  onCheck: () => void;
}) => {
  if (writing) {
    return (
      <p
        className='flex items-center gap-1.5 text-muted-foreground text-xs'
        data-testid='admin-app-insight-writing'
      >
        <Spinner className='size-3' />
        Being written. This takes a minute or two.
      </p>
    );
  }
  if (late) {
    return (
      <p
        className='flex flex-wrap items-center gap-1.5 text-xs'
        data-testid='admin-app-insight-late'
      >
        Still being written after two minutes.
        <Button variant='outline' size='sm' className='h-6 gap-1 px-2 text-xs' onClick={onCheck}>
          <ArrowClockwiseIcon className='size-3' />
          Check again
        </Button>
      </p>
    );
  }
  if (repeated) {
    return (
      <p className='text-muted-foreground text-xs' data-testid='admin-app-insight-repeated'>
        This was already asked for, so this is that answer.
      </p>
    );
  }
  return null;
};
