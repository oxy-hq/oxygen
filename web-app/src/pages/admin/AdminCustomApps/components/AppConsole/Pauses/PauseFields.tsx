import { type ReactNode, useId } from "react";
import { Textarea } from "@/components/ui/shadcn/textarea";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/shadcn/toggle-group";
import { cn } from "@/libs/shadcn/utils";
import { ADMIN_TONE } from "@/pages/admin/components/adminTone";
import type { PauseScope } from "@/types/appPauses";
import { DURATIONS, type DurationId } from "./pauses";

const TOGGLE_GROUP = "w-fit gap-0 border border-border/60 p-0.5";
const TOGGLE_ITEM = "h-6 px-2 text-xs data-[state=on]:bg-muted";

interface PauseFieldsProps {
  testId: string;
  scopeChoice: boolean;
  reasonRequired: boolean;
  pending: boolean;
  reason: string;
  onReason: (reason: string) => void;
  /** The reason's problem, already filtered to the moment it should be shown. */
  problem: string | null;
  duration: DurationId;
  onDuration: (duration: DurationId) => void;
  scope: PauseScope;
  onScope: (scope: PauseScope) => void;
}

/** The fields of a pause: what to hold (a function with a schedule), why, and for how long. */
export const PauseFields = (props: PauseFieldsProps) => (
  <div className='flex flex-col gap-3'>
    {props.scopeChoice && <ScopeField {...props} />}
    <ReasonField {...props} />
    <DurationField {...props} />
  </div>
);

const ScopeField = ({ testId, scope, onScope }: PauseFieldsProps) => (
  <Field label='What to hold'>
    <ToggleGroup
      type='single'
      size='sm'
      value={scope}
      onValueChange={(v) => v && onScope(v as PauseScope)}
      className={TOGGLE_GROUP}
      aria-label='What to hold'
      data-testid={`${testId}-scope`}
    >
      <ToggleGroupItem value='all' className={TOGGLE_ITEM} data-testid={`${testId}-scope-all`}>
        Everything
      </ToggleGroupItem>
      <ToggleGroupItem
        value='schedule'
        className={TOGGLE_ITEM}
        data-testid={`${testId}-scope-schedule`}
      >
        Schedule only
      </ToggleGroupItem>
    </ToggleGroup>
  </Field>
);

const ReasonField = ({
  testId,
  reasonRequired,
  pending,
  reason,
  onReason,
  problem
}: PauseFieldsProps) => {
  const reasonId = useId();
  return (
    <Field
      label={reasonRequired ? "Reason, kept in the audit log" : "Reason (optional)"}
      htmlFor={reasonId}
    >
      <Textarea
        id={reasonId}
        value={reason}
        onChange={(e) => onReason(e.target.value)}
        disabled={pending}
        autoFocus
        aria-invalid={problem ? true : undefined}
        className='min-h-16 text-xs md:text-xs'
        data-testid={`${testId}-reason`}
      />
      {problem && (
        <p
          role='alert'
          className={cn("text-xs", ADMIN_TONE.danger.text)}
          data-testid={`${testId}-reason-problem`}
        >
          {problem}
        </p>
      )}
    </Field>
  );
};

const DurationField = ({ testId, duration, onDuration }: PauseFieldsProps) => (
  <Field label='How long'>
    <ToggleGroup
      type='single'
      size='sm'
      value={duration}
      onValueChange={(v) => v && onDuration(v as DurationId)}
      className={TOGGLE_GROUP}
      aria-label='How long'
      data-testid={`${testId}-duration`}
    >
      {DURATIONS.map((d) => (
        <ToggleGroupItem
          key={d.id}
          value={d.id}
          className={TOGGLE_ITEM}
          data-testid={`${testId}-duration-${d.id}`}
        >
          {d.label}
        </ToggleGroupItem>
      ))}
    </ToggleGroup>
  </Field>
);

const Field = ({
  label,
  htmlFor,
  children
}: {
  label: string;
  htmlFor?: string;
  children: ReactNode;
}) => (
  <div className='flex flex-col gap-1.5'>
    <label htmlFor={htmlFor} className='font-medium text-xs'>
      {label}
    </label>
    {children}
  </div>
);
