import { GearIcon, MagnifyingGlassIcon } from "@phosphor-icons/react";
import type React from "react";
import { Button } from "@/components/ui/shadcn/button";
import { Input } from "@/components/ui/shadcn/input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue
} from "@/components/ui/shadcn/select";
import { cn } from "@/libs/shadcn/utils";
import { JOB_TYPE, JOB_TYPES, type JobType } from "../../components/constants";

export interface JobFilters {
  type: "all" | JobType;
  state: "all" | "enabled" | "disabled";
  health: "all" | "healthy" | "error";
  search: string;
  /** Show system daemon jobs (pre-aggregation), as the Runs page's System filter shows
   *  their runs. Off by default. */
  includeSystem: boolean;
}

export const DEFAULT_JOB_FILTERS: JobFilters = {
  type: "all",
  state: "all",
  health: "all",
  search: "",
  includeSystem: false
};

/** Every job type the catalog files a schedule under (`targetKindToJobType`). */
const TYPE_OPTIONS: { value: JobFilters["type"]; label: string }[] = [
  { value: "all", label: "All types" },
  ...JOB_TYPES.map((t) => ({ value: t, label: JOB_TYPE[t].label }))
];

const FilterSelect = <T extends string>({
  value,
  onChange,
  options,
  width
}: {
  value: T;
  onChange: (v: T) => void;
  options: { value: T; label: string }[];
  width: string;
}) => (
  <Select value={value} onValueChange={(v) => onChange(v as T)}>
    <SelectTrigger className={width} size='sm'>
      <SelectValue />
    </SelectTrigger>
    <SelectContent>
      {options.map((o) => (
        <SelectItem key={o.value} value={o.value}>
          {o.label}
        </SelectItem>
      ))}
    </SelectContent>
  </Select>
);

/** Filter + search bar for the job catalog. */
export const JobsFilterBar: React.FC<{
  value: JobFilters;
  onChange: (next: JobFilters) => void;
}> = ({ value, onChange }) => {
  const patch = (p: Partial<JobFilters>) => onChange({ ...value, ...p });

  return (
    <div className='flex flex-wrap items-center gap-2'>
      <FilterSelect
        value={value.type}
        onChange={(type) => patch({ type })}
        width='w-40'
        options={TYPE_OPTIONS}
      />
      <FilterSelect
        value={value.state}
        onChange={(state) => patch({ state })}
        width='w-32'
        options={[
          { value: "all", label: "All states" },
          { value: "enabled", label: "Enabled" },
          { value: "disabled", label: "Disabled" }
        ]}
      />
      <FilterSelect
        value={value.health}
        onChange={(health) => patch({ health })}
        width='w-32'
        options={[
          { value: "all", label: "All health" },
          { value: "healthy", label: "Healthy" },
          { value: "error", label: "Has error" }
        ]}
      />
      <div className='relative ml-auto'>
        <MagnifyingGlassIcon className='absolute top-1/2 left-2 h-3.5 w-3.5 -translate-y-1/2 text-muted-foreground' />
        <Input
          value={value.search}
          onChange={(e) => patch({ search: e.target.value })}
          placeholder='Search jobs'
          className='h-8 w-52 pl-7'
        />
      </div>
      <Button
        variant='outline'
        size='sm'
        className={cn(
          "h-8",
          value.includeSystem && "border-muted-foreground/40 bg-muted text-foreground"
        )}
        onClick={() => patch({ includeSystem: !value.includeSystem })}
        title='System-managed daemon jobs (pre-aggregation)'
      >
        <GearIcon className='h-3.5 w-3.5' />
        {value.includeSystem ? "System: on" : "System: off"}
      </Button>
    </div>
  );
};
