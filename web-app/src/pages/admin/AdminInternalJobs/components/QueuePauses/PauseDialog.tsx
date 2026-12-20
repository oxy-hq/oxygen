import { useState } from "react";
import { Controller, type UseFormReturn, useForm } from "react-hook-form";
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
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue
} from "@/components/ui/shadcn/select";
import { useCreatePause, useLatency } from "@/hooks/api/internalJobs";
import {
  consequence,
  PAUSE_DEFAULTS,
  PAUSE_DURATIONS,
  type PauseDuration,
  type PauseFormValues,
  toPauseBody,
  validatePause
} from "./pausesModel";

const SCOPES: { id: PauseFormValues["scope"]; label: string }[] = [
  { id: "all", label: "Everything" },
  { id: "source_type", label: "One kind of work" },
  { id: "workspace", label: "One workspace" }
];

/**
 * Pause…: scope, target, reason, duration, then a second step that states the consequence
 * and ends in the confirm. Creating a pause writes production, so nothing is sent from the
 * first step.
 */
export const PauseDialog = ({
  open,
  onOpenChange
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
}) => (
  <Dialog open={open} onOpenChange={onOpenChange}>
    <DialogContent data-testid='admin-internal-jobs-pause-dialog'>
      {/* Mounted only while open, so each opening starts from the defaults on step one. */}
      {open ? <PauseDialogBody onDone={() => onOpenChange(false)} /> : null}
    </DialogContent>
  </Dialog>
);

type Form = UseFormReturn<PauseFormValues>;

const PauseDialogBody = ({ onDone }: { onDone: () => void }) => {
  const [step, setStep] = useState<"form" | "confirm">("form");
  const form = useForm<PauseFormValues>({ defaultValues: PAUSE_DEFAULTS });
  if (step === "confirm") {
    return <ConfirmStep values={form.getValues()} onBack={() => setStep("form")} onDone={onDone} />;
  }
  return <FormStep form={form} onReview={() => setStep("confirm")} onCancel={onDone} />;
};

const ConfirmStep = ({
  values,
  onBack,
  onDone
}: {
  values: PauseFormValues;
  onBack: () => void;
  onDone: () => void;
}) => {
  const create = useCreatePause();
  return (
    <>
      <DialogHeader>
        <DialogTitle>Confirm the pause</DialogTitle>
        <DialogDescription data-testid='admin-internal-jobs-pause-consequence'>
          {consequence(values)}
        </DialogDescription>
      </DialogHeader>
      <DialogFooter>
        <Button variant='outline' onClick={onBack} disabled={create.isPending}>
          Back
        </Button>
        <Button
          disabled={create.isPending}
          onClick={() => create.mutate(toPauseBody(values), { onSuccess: onDone })}
          data-testid='admin-internal-jobs-pause-confirm'
        >
          {create.isPending ? "Pausing…" : "Pause"}
        </Button>
      </DialogFooter>
    </>
  );
};

const FormStep = ({
  form,
  onReview,
  onCancel
}: {
  form: Form;
  onReview: () => void;
  onCancel: () => void;
}) => (
  <form onSubmit={form.handleSubmit(onReview)} noValidate className='space-y-4'>
    <DialogHeader>
      <DialogTitle>Pause work</DialogTitle>
      <DialogDescription>Hold new runs from starting. Nothing is lost.</DialogDescription>
    </DialogHeader>
    <ScopeField form={form} />
    {form.watch("scope") !== "all" ? <TargetField form={form} /> : null}
    <ReasonField form={form} />
    <DurationField form={form} />
    <DialogFooter>
      <Button type='button' variant='outline' onClick={onCancel}>
        Cancel
      </Button>
      <Button type='submit' data-testid='admin-internal-jobs-pause-review'>
        Review…
      </Button>
    </DialogFooter>
  </form>
);

const ScopeField = ({ form }: { form: Form }) => (
  <fieldset className='space-y-1.5' data-testid='admin-internal-jobs-pause-scope'>
    <legend className='mb-1.5 font-medium text-xs'>What to pause</legend>
    {SCOPES.map((s) => (
      <label key={s.id} className='flex items-center gap-2 text-xs'>
        <input
          type='radio'
          value={s.id}
          className='size-3.5 accent-foreground'
          data-testid={`admin-internal-jobs-pause-scope-${s.id}`}
          {...form.register("scope")}
        />
        {s.label}
      </label>
    ))}
  </fieldset>
);

/** The kind or workspace to hold; a kind suggests only what a pause can actually hold. */
const TargetField = ({ form }: { form: Form }) => {
  const latency = useLatency(24);
  const kinds = latency.data?.pause_kinds ?? [];
  const scope = form.watch("scope");
  const error = form.formState.errors.target;
  const isKind = scope === "source_type";
  return (
    <div className='space-y-1.5'>
      <Label htmlFor='pause-target' className='text-xs'>
        {isKind ? "Kind of work" : "Workspace id"}
      </Label>
      <Input
        id='pause-target'
        list={isKind ? "pause-kinds" : undefined}
        placeholder={isKind ? "airway" : "00000000-0000-0000-0000-000000000000"}
        autoComplete='off'
        spellCheck={false}
        className='font-mono text-xs md:text-xs'
        aria-invalid={!!error}
        data-testid='admin-internal-jobs-pause-target'
        {...form.register("target", { validate: (_, all) => validatePause(all).target ?? true })}
      />
      <datalist id='pause-kinds'>
        {kinds.map((k) => (
          <option key={k} value={k} />
        ))}
      </datalist>
      <FieldError message={error?.message} />
    </div>
  );
};

const ReasonField = ({ form }: { form: Form }) => {
  const error = form.formState.errors.reason;
  return (
    <div className='space-y-1.5'>
      <Label htmlFor='pause-reason' className='text-xs'>
        Reason
      </Label>
      <Input
        id='pause-reason'
        placeholder='Why is this paused?'
        autoComplete='off'
        className='text-xs md:text-xs'
        aria-invalid={!!error}
        data-testid='admin-internal-jobs-pause-reason'
        {...form.register("reason", { validate: (_, all) => validatePause(all).reason ?? true })}
      />
      <FieldError message={error?.message} />
    </div>
  );
};

const DurationField = ({ form }: { form: Form }) => (
  <div className='space-y-1.5'>
    <Label className='text-xs'>For how long</Label>
    <Controller
      control={form.control}
      name='duration'
      render={({ field }) => (
        <Select value={field.value} onValueChange={(v) => field.onChange(v as PauseDuration)}>
          <SelectTrigger className='h-8 w-48' data-testid='admin-internal-jobs-pause-duration'>
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {PAUSE_DURATIONS.map((d) => (
              <SelectItem key={d.id} value={d.id}>
                {d.label}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      )}
    />
  </div>
);

const FieldError = ({ message }: { message: string | undefined }) =>
  message ? (
    <p role='alert' className='text-destructive text-xs'>
      {message}
    </p>
  ) : null;
