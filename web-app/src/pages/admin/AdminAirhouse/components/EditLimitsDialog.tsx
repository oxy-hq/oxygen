import { useState } from "react";
import { toast } from "sonner";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle
} from "@/components/ui/shadcn/dialog";
import { Input } from "@/components/ui/shadcn/input";
import { airhouseErrorMessage, useSetAirhouseLimits } from "@/hooks/api/airhouse/useAdminAirhouse";
import { ExpandableText } from "../../AdminAirhouseStats/components/ExpandableText";
import {
  APPLIES_COPY,
  CLEARED,
  type Draft,
  draftOf,
  formatValue,
  hasOverrides,
  isDirty,
  LIMITS,
  type LimitValues,
  maxFor,
  parseDraft,
  type TenantLimits
} from "../limitsModel";

interface Props {
  workspaceId: string;
  workspaceName: string;
  limits: TenantLimits;
  onClose: () => void;
}

const buttonClass =
  "inline-flex items-center gap-1 border px-3 py-1.5 text-xs outline-none transition-colors hover:bg-accent focus-visible:ring-2 focus-visible:ring-ring/50 disabled:opacity-50";

/**
 * Edit a tenant's three query limits. An empty field is "use the server's default", so
 * saving replaces the whole override: nothing is left from before that the form does not
 * show. Mounted only while open, so each opening starts from what is stored.
 */
export const EditLimitsDialog = ({ workspaceId, workspaceName, limits, onClose }: Props) => {
  const [draft, setDraft] = useState<Draft>(() => draftOf(limits.overrides));
  const [error, setError] = useState<string | null>(null);
  const save = useSetAirhouseLimits(workspaceId);

  const parsed = parseDraft(draft, limits.ceiling);
  const dirty = isDirty(draft, limits.overrides, limits.ceiling);
  const canSave = parsed.values !== null && dirty && !save.isPending;

  const submit = async (values: LimitValues, done: string) => {
    setError(null);
    try {
      await save.mutateAsync(values);
      toast.success(done);
      onClose();
    } catch (err) {
      setError(airhouseErrorMessage(err, "Could not save the limits."));
    }
  };

  return (
    <Dialog open onOpenChange={(open) => !open && !save.isPending && onClose()}>
      <DialogContent data-testid='admin-airhouse-limits-dialog'>
        <DialogHeader>
          <DialogTitle>Query limits for {workspaceName}</DialogTitle>
          <DialogDescription data-testid='admin-airhouse-limits-applies'>
            {APPLIES_COPY}
          </DialogDescription>
        </DialogHeader>

        <form
          className='flex flex-col gap-3'
          onSubmit={(e) => {
            e.preventDefault();
            if (canSave && parsed.values)
              void submit(parsed.values, `Limits saved for ${workspaceName}`);
          }}
        >
          {LIMITS.map((spec) => {
            const fieldError = parsed.errors[spec.key];
            const max = maxFor(spec, limits.ceiling[spec.key]);
            const id = `admin-airhouse-limit-input-${spec.key}`;
            return (
              <div key={spec.key} className='flex flex-col gap-1'>
                <label htmlFor={id} className='font-medium text-xs'>
                  {spec.label} <span className='text-muted-foreground'>({spec.unit})</span>
                </label>
                <Input
                  id={id}
                  inputMode='numeric'
                  autoComplete='off'
                  value={draft[spec.key]}
                  placeholder={String(limits.default[spec.key] ?? "default")}
                  aria-invalid={fieldError !== undefined}
                  onChange={(e) => setDraft((d) => ({ ...d, [spec.key]: e.target.value }))}
                  data-testid={`admin-airhouse-limit-input-${spec.key}`}
                />
                {fieldError ? (
                  <p
                    className='text-destructive text-xs'
                    role='alert'
                    data-testid={`admin-airhouse-limit-error-${spec.key}`}
                  >
                    {fieldError}
                  </p>
                ) : (
                  <p
                    className='text-muted-foreground text-xs'
                    data-testid={`admin-airhouse-limit-help-${spec.key}`}
                  >
                    Empty uses the default, {formatValue(limits.default[spec.key], spec.unit)}. 1 to{" "}
                    {formatValue(max, spec.unit)}.
                  </p>
                )}
              </div>
            );
          })}

          {error !== null && (
            <div
              className='text-destructive'
              role='alert'
              data-testid='admin-airhouse-limits-save-error'
            >
              <ExpandableText text={error} />
            </div>
          )}

          <DialogFooter className='gap-2'>
            <button
              type='button'
              onClick={() => void submit(CLEARED, `Overrides cleared for ${workspaceName}`)}
              disabled={!hasOverrides(limits) || save.isPending}
              className={`${buttonClass} sm:mr-auto`}
              data-testid='admin-airhouse-limits-clear'
            >
              Clear overrides
            </button>
            <button
              type='button'
              onClick={onClose}
              disabled={save.isPending}
              className={buttonClass}
              data-testid='admin-airhouse-limits-cancel'
            >
              Cancel
            </button>
            <button
              type='submit'
              disabled={!canSave}
              className={buttonClass}
              data-testid='admin-airhouse-limits-save'
            >
              {save.isPending ? "Saving…" : "Save"}
            </button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
};
