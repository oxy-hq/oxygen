import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue
} from "@/components/ui/shadcn/select";
import { cn } from "@/libs/shadcn/utils";

export type AdminSelectOption = { value: string; label: string };

/**
 * The admin's compact select: the design system's (`components/ui/shadcn/select`, the
 * SDK's `oxy-ui-select`) at the console's 28px row height, with the options as data.
 *
 * Every other select in the web app is that component; the console's environment
 * switch and its filters were the browser's own `<select>`, which drew its arrow
 * against the edge and its list in the browser's style. An option may mean "any"
 * with the empty string, which the design system's select reserves for "nothing
 * picked", so it travels under a stand-in value here.
 */
const ANY = "__admin-select-any__";
const toItem = (value: string) => (value === "" ? ANY : value);
const fromItem = (value: string) => (value === ANY ? "" : value);

export const AdminSelect = ({
  value,
  onChange,
  options,
  label,
  id,
  className,
  testId,
  disabled,
  mono
}: {
  value: string;
  onChange: (value: string) => void;
  options: AdminSelectOption[];
  /** The accessible name, when no `<label htmlFor={id}>` names it. */
  label?: string;
  id?: string;
  className?: string;
  testId?: string;
  disabled?: boolean;
  /** Options that are identifiers (paths, ids) read in the mono face. */
  mono?: boolean;
}) => (
  <Select value={toItem(value)} onValueChange={(v) => onChange(fromItem(v))} disabled={disabled}>
    <SelectTrigger
      id={id}
      size='sm'
      aria-label={label}
      className={cn("h-7! max-w-full gap-1.5 px-2 py-0 text-xs", mono && "font-mono", className)}
      data-testid={testId}
    >
      <SelectValue />
    </SelectTrigger>
    <SelectContent>
      {options.map((o) => (
        <SelectItem
          key={o.value}
          value={toItem(o.value)}
          className={cn("text-xs", mono && "font-mono")}
        >
          {o.label}
        </SelectItem>
      ))}
    </SelectContent>
  </Select>
);
