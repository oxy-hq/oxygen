import { Input } from "@/components/ui/shadcn/input";
import { Label } from "@/components/ui/shadcn/label";
import { AdminSelect } from "../../components/AdminSelect";
import {
  EXPIRY_PRESET_OPTIONS,
  type ExpiryChoice,
  type ExpiryPreset,
  expiryError
} from "../grantTiming";

/**
 * When a grant lapses: None, a number of days, or a date. One row, nothing hidden: the
 * date input is always there, and typing in it is the same as choosing "Pick a date".
 * Shared by the grants page's form and the per-person dialog, so the two cannot differ.
 */
export const ExpiryField = ({
  choice,
  onChange,
  disabled,
  idPrefix = "grant"
}: {
  choice: ExpiryChoice;
  onChange: (next: ExpiryChoice) => void;
  disabled?: boolean;
  idPrefix?: string;
}) => {
  const error = expiryError(choice, new Date());
  return (
    <div data-testid='admin-grant-expiry'>
      <Label htmlFor={`${idPrefix}-expiry`} className='text-xs'>
        Expires
      </Label>
      <div className='mt-1 flex items-center gap-2'>
        <AdminSelect
          id={`${idPrefix}-expiry`}
          label='Expires'
          value={choice.preset}
          disabled={disabled}
          options={EXPIRY_PRESET_OPTIONS}
          onChange={(value) => onChange({ preset: value as ExpiryPreset, date: "" })}
          className='w-36'
          testId='admin-grant-expiry-preset'
        />
        <Input
          type='date'
          aria-label='Expiry date'
          value={choice.date}
          disabled={disabled}
          onChange={(e) =>
            onChange(
              e.target.value
                ? { preset: "date", date: e.target.value }
                : { preset: "none", date: "" }
            )
          }
          className='w-40'
          data-testid='admin-grant-expiry-date'
        />
      </div>
      {error ? (
        <p className='mt-1 text-status-error text-xs' data-testid='admin-grant-expiry-error'>
          {error}
        </p>
      ) : null}
    </div>
  );
};
