import { useState } from "react";
import { type UseFormReturn, useForm } from "react-hook-form";
import { Button } from "@/components/ui/shadcn/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle
} from "@/components/ui/shadcn/dialog";
import { Input } from "@/components/ui/shadcn/input";
import { Label } from "@/components/ui/shadcn/label";
import { useSetLaneLimit } from "@/hooks/api/internalJobs";
import type { Lane } from "@/services/api/internalJobs";
import {
  hasLimit,
  type LaneFormField,
  type LaneFormValues,
  laneFormDefaults,
  limitConsequence,
  nextLimits,
  toLaneBody,
  validateLaneForm
} from "./lanesModel";

/**
 * Change…: the two limits and a reason, then a second step that states the consequence and
 * ends in the confirm. Nothing is sent from the first step.
 */
export const LaneLimitDialog = ({ lane, onClose }: { lane: Lane | null; onClose: () => void }) => (
  <Dialog open={lane !== null} onOpenChange={(open) => !open && onClose()}>
    <DialogContent data-testid='admin-internal-jobs-lane-limit-dialog'>
      {/* Mounted only while open, so each opening starts from the lane's limits on step one. */}
      {lane ? <LaneLimitBody key={lane.lane} lane={lane} onDone={onClose} /> : null}
    </DialogContent>
  </Dialog>
);

type Form = UseFormReturn<LaneFormValues>;

const LaneLimitBody = ({ lane, onDone }: { lane: Lane; onDone: () => void }) => {
  const [step, setStep] = useState<"form" | "confirm">("form");
  const form = useForm<LaneFormValues>({ defaultValues: laneFormDefaults(lane) });
  if (step === "confirm") {
    return (
      <ConfirmStep
        lane={lane}
        values={form.getValues()}
        onBack={() => setStep("form")}
        onDone={onDone}
      />
    );
  }
  return <FormStep lane={lane} form={form} onReview={() => setStep("confirm")} onCancel={onDone} />;
};

const ConfirmStep = ({
  lane,
  values,
  onBack,
  onDone
}: {
  lane: Lane;
  values: LaneFormValues;
  onBack: () => void;
  onDone: () => void;
}) => {
  const save = useSetLaneLimit();
  return (
    <>
      <DialogHeader>
        <DialogTitle>Confirm the limit on {lane.lane}</DialogTitle>
        <DialogDescription data-testid='admin-internal-jobs-lane-limit-consequence'>
          {limitConsequence(lane, nextLimits(values))}
        </DialogDescription>
      </DialogHeader>
      <DialogFooter>
        <Button variant='outline' onClick={onBack} disabled={save.isPending}>
          Back
        </Button>
        <Button
          disabled={save.isPending}
          onClick={() =>
            save.mutate({ lane: lane.lane, body: toLaneBody(values) }, { onSuccess: onDone })
          }
          data-testid='admin-internal-jobs-lane-limit-confirm'
        >
          {save.isPending ? "Saving…" : "Save"}
        </Button>
      </DialogFooter>
    </>
  );
};

const FormStep = ({
  lane,
  form,
  onReview,
  onCancel
}: {
  lane: Lane;
  form: Form;
  onReview: () => void;
  onCancel: () => void;
}) => {
  // Lifting still needs a reason, so it goes through the same validation into the confirm.
  const remove = () => {
    form.setValue("maxInFlight", "");
    form.setValue("perWorkspace", "");
    void form.handleSubmit(onReview)();
  };
  return (
    <form onSubmit={form.handleSubmit(onReview)} noValidate className='space-y-4'>
      <DialogHeader>
        <DialogTitle>Limit {lane.lane}</DialogTitle>
        <DialogDescription>Runs over a limit wait. Runs already going finish.</DialogDescription>
      </DialogHeader>
      <LimitField
        form={form}
        name='maxInFlight'
        label='Runs in flight, all workspaces'
        testId='max-in-flight'
        help='0 closes the lane. Empty means no limit.'
      />
      <LimitField
        form={form}
        name='perWorkspace'
        label='Runs in flight, per workspace'
        testId='per-workspace'
      />
      <LimitField form={form} name='reason' label='Reason' testId='reason' text />
      <DialogFooter>
        {hasLimit(lane) ? (
          <Button
            type='button'
            variant='outline'
            className='mr-auto'
            onClick={remove}
            data-testid='admin-internal-jobs-lane-limit-remove'
          >
            Remove limit
          </Button>
        ) : null}
        <Button type='button' variant='outline' onClick={onCancel}>
          Cancel
        </Button>
        <Button type='submit' data-testid='admin-internal-jobs-lane-limit-submit'>
          Review…
        </Button>
      </DialogFooter>
    </form>
  );
};

const LimitField = ({
  form,
  name,
  label,
  testId,
  help,
  text = false
}: {
  form: Form;
  name: LaneFormField;
  label: string;
  testId: string;
  help?: string;
  /** A free-text field (the reason) rather than a whole number. */
  text?: boolean;
}) => {
  const error = form.formState.errors[name];
  const id = `lane-limit-${testId}`;
  return (
    <div className='space-y-1.5'>
      <Label htmlFor={id} className='text-xs'>
        {label}
      </Label>
      <Input
        id={id}
        inputMode={text ? undefined : "numeric"}
        placeholder={text ? "Why change this?" : "No limit"}
        autoComplete='off'
        className='text-xs md:text-xs'
        aria-invalid={!!error}
        data-testid={`admin-internal-jobs-lane-limit-${testId}`}
        {...form.register(name, { validate: (_, all) => validateLaneForm(all)[name] ?? true })}
      />
      {help ? <p className='text-muted-foreground text-xs'>{help}</p> : null}
      {error?.message ? (
        <p role='alert' className='text-destructive text-xs'>
          {error.message}
        </p>
      ) : null}
    </div>
  );
};
