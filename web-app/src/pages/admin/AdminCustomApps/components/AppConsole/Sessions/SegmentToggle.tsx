import { ToggleGroup, ToggleGroupItem } from "@/components/ui/shadcn/toggle-group";

/**
 * A compact single-choice picker (a window, a playback speed) in the shape the
 * Invocations panel's window picker has, so the console's pickers read as one control.
 */
export function SegmentToggle<T extends string | number>({
  value,
  options,
  onChange,
  label,
  testId
}: {
  value: T;
  options: readonly { value: T; label: string }[];
  onChange: (next: T) => void;
  /** What is being picked, for a screen reader. */
  label: string;
  testId: string;
}) {
  return (
    <ToggleGroup
      type='single'
      size='sm'
      value={String(value)}
      onValueChange={(next) => {
        const picked = options.find((o) => String(o.value) === next);
        if (picked) onChange(picked.value);
      }}
      className='gap-0 border border-border/60 p-0.5'
      aria-label={label}
      data-testid={testId}
    >
      {options.map((o) => (
        <ToggleGroupItem
          key={String(o.value)}
          value={String(o.value)}
          className='h-5 px-1.5 text-[11px] data-[state=on]:bg-muted'
        >
          {o.label}
        </ToggleGroupItem>
      ))}
    </ToggleGroup>
  );
}
