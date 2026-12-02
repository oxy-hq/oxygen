import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue
} from "@/components/ui/shadcn/select";

const ALL = "__all__";

/** Pick one decision, or all of them. */
export default function DecisionFilter({
  names,
  value,
  onChange
}: {
  names: string[];
  value: string | undefined;
  onChange: (name: string | undefined) => void;
}) {
  return (
    <Select value={value ?? ALL} onValueChange={(v) => onChange(v === ALL ? undefined : v)}>
      <SelectTrigger
        className='w-64'
        aria-label='Filter by decision'
        data-testid='decision-filter-name'
      >
        <SelectValue />
      </SelectTrigger>
      <SelectContent>
        <SelectItem value={ALL}>All decisions</SelectItem>
        {names.map((n) => (
          <SelectItem key={n} value={n} className='font-mono'>
            {n}
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  );
}
