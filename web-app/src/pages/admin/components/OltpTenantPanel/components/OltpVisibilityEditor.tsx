import { useState } from "react";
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
import { Button } from "@/components/ui/shadcn/button";
import { Checkbox } from "@/components/ui/shadcn/checkbox";
import type { useSetOltpVisibility } from "@/hooks/api/oltp/useAdminOltp";
import { type VisibilitySchema, visibilityChanges } from "../visibilityChanges";

/**
 * The explicit mode for changing which schemas the read-only analyst can read.
 *
 * A checkbox per schema (a real `role="checkbox"` with its state), then Save, then a
 * confirm that names every schema analytics will gain or lose. Nothing is written until
 * that confirm: this changes what analysts can query on production, and `app_*` may
 * hold regulated live state.
 */
export const OltpVisibilityEditor = ({
  schemas,
  visibility,
  onDone
}: {
  schemas: readonly VisibilitySchema[];
  visibility: ReturnType<typeof useSetOltpVisibility>;
  onDone: () => void;
}) => {
  const [draft, setDraft] = useState<Record<string, boolean>>({});
  const [confirming, setConfirming] = useState(false);
  const [saving, setSaving] = useState(false);
  const changes = visibilityChanges(schemas, draft);

  const apply = async () => {
    setSaving(true);
    try {
      // One writer at a time: each call returns the whole connection info, and the last
      // one to land is what the panel shows.
      for (const c of changes) {
        await visibility.mutateAsync({ writer: c.writer, visible: c.visible });
      }
      onDone();
    } catch {
      // The hook already toasted the server's message; keep the editor open to retry.
    } finally {
      setSaving(false);
      setConfirming(false);
    }
  };

  return (
    <div className='flex flex-col gap-2' data-testid='admin-org-oltp-visibility-editor'>
      <fieldset className='flex flex-col gap-1.5'>
        <legend className='mb-1 text-muted-foreground text-xs'>
          Checked schemas are readable by the read-only analyst.
        </legend>
        {schemas.map((s) => {
          const id = `oltp-visibility-${s.schema}`;
          return (
            <label key={s.schema} htmlFor={id} className='flex items-center gap-2 text-xs'>
              <Checkbox
                id={id}
                checked={draft[s.schema] ?? s.analytics_visible}
                onCheckedChange={(v) => setDraft({ ...draft, [s.schema]: v === true })}
                disabled={saving}
                data-testid={`admin-org-oltp-visibility-${s.schema}`}
              />
              <span className='font-mono'>{s.schema}</span>
              <span className='text-muted-foreground'>{s.kind}</span>
            </label>
          );
        })}
      </fieldset>
      <div className='flex items-center gap-1.5'>
        <Button
          size='sm'
          className='h-7 px-2 text-xs'
          disabled={changes.length === 0 || saving}
          onClick={() => setConfirming(true)}
          data-testid='admin-org-oltp-visibility-save'
        >
          Save…
        </Button>
        <Button
          size='sm'
          variant='ghost'
          className='h-7 px-2 text-xs'
          disabled={saving}
          onClick={onDone}
          data-testid='admin-org-oltp-visibility-cancel'
        >
          Cancel
        </Button>
      </div>

      <AlertDialog
        open={confirming}
        onOpenChange={(open) => !open && !saving && setConfirming(false)}
      >
        <AlertDialogContent data-testid='admin-org-oltp-visibility-confirm-dialog'>
          <AlertDialogHeader>
            <AlertDialogTitle>Change what analytics can read?</AlertDialogTitle>
            <AlertDialogDescription asChild>
              <div className='space-y-2 text-xs'>
                <p>The read-only analyst's grants change now, on this database:</p>
                <ul className='space-y-1'>
                  {changes.map((c) => (
                    <li key={c.schema}>
                      <span className='font-mono'>{c.schema}</span>:{" "}
                      {c.visible ? "analytics can read it" : "hidden from analytics"}
                    </li>
                  ))}
                </ul>
              </div>
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel disabled={saving}>Cancel</AlertDialogCancel>
            <AlertDialogAction
              disabled={saving}
              onClick={(e) => {
                e.preventDefault();
                void apply();
              }}
              data-testid='admin-org-oltp-visibility-confirm'
            >
              {saving ? "Saving…" : "Change visibility"}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </div>
  );
};
