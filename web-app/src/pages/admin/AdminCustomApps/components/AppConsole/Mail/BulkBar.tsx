import { useState } from "react";
import { toast } from "sonner";
import { ConfirmDialog } from "@/components/settings/SettingsDialog/sections/organization/ApiAccess/shared/ConfirmDialog";
import { Button } from "@/components/ui/shadcn/button";
import { useBulkDiscardMail, useBulkReleaseMail } from "@/hooks/api/customApps/useAppMail";
import { countOf } from "@/pages/admin/utils";
import { environmentLabel } from "../../AppDetail/components/Secrets/environmentLabel";
import { type BulkNote, bulkDiscardNote, bulkReleaseNote } from "./bulkModel";

type Verb = "release" | "discard";
const BUTTON = "h-7 px-2 text-xs";

const say = ({ ok, text }: BulkNote) => (ok ? toast.success : toast.warning)(text);

/** What to do with the ticked messages, all at once, after one confirm that counts them. */
export const BulkBar = ({
  appId,
  environment,
  selected,
  onClear
}: {
  appId: string;
  environment: string;
  selected: string[];
  onClear: () => void;
}) => {
  const release = useBulkReleaseMail(appId, environment);
  const discard = useBulkDiscardMail(appId, environment);
  // The ids are taken when the confirm opens, so it acts on the messages it counted. `open`
  // is apart, so the words stay while the dialog animates out.
  const [asked, setAsked] = useState<{ open: boolean; verb: Verb; ids: string[] }>({
    open: false,
    verb: "release",
    ids: []
  });
  const ask = (verb: Verb) => setAsked({ open: true, verb, ids: selected });
  const close = () => setAsked((last) => ({ ...last, open: false }));
  const releasing = asked.verb === "release";
  const count = countOf(asked.ids.length, "message");
  const confirm = () =>
    releasing
      ? release.mutate(asked.ids, { onSuccess: (r) => say(bulkReleaseNote(r)), onSettled: close })
      : discard.mutate(asked.ids, { onSuccess: (r) => say(bulkDiscardNote(r)), onSettled: close });

  return (
    <>
      {selected.length > 0 ? (
        <div
          className='mb-1 flex flex-wrap items-center gap-2 bg-row-selected px-2 py-1 text-xs'
          data-testid='apps-console-mail-bulk'
        >
          <span role='status'>{selected.length} selected</span>
          <Button
            type='button'
            size='sm'
            className={BUTTON}
            onClick={() => ask("release")}
            data-testid='apps-console-mail-bulk-release'
          >
            Release
          </Button>
          <Button
            type='button'
            variant='outline'
            size='sm'
            className={BUTTON}
            onClick={() => ask("discard")}
            data-testid='apps-console-mail-bulk-discard'
          >
            Discard
          </Button>
          <Button
            type='button'
            variant='ghost'
            size='sm'
            className={BUTTON}
            onClick={onClear}
            data-testid='apps-console-mail-bulk-clear'
          >
            Clear
          </Button>
        </div>
      ) : null}
      <ConfirmDialog
        open={asked.open}
        onOpenChange={(open) => !open && close()}
        title={
          releasing ? `Release ${count} in ${environmentLabel(environment)}?` : `Discard ${count}?`
        }
        confirmLabel={releasing ? "Release" : "Discard"}
        cancelLabel={releasing ? "Cancel" : "Keep"}
        destructive={!releasing}
        isPending={release.isPending || discard.isPending}
        onConfirm={confirm}
        testId='apps-console-mail-bulk-dialog'
      >
        <p>
          {releasing
            ? "The function runs once for each message."
            : "They are deleted and cannot be brought back."}
        </p>
      </ConfirmDialog>
    </>
  );
};
