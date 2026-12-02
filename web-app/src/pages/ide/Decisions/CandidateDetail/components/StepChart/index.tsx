import { useMemo, useState } from "react";
import EChart from "@/components/Echarts/EChart";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue
} from "@/components/ui/shadcn/select";
import useTheme from "@/stores/useTheme";
import type { DecisionDetailView } from "@/types/decision";
import { axesOf, stepSeries } from "../../stepSeries";
import { stepChartOption } from "./chartSpec";

type Rows = DecisionDetailView["rows"];

function Picker({
  label,
  value,
  options,
  onChange
}: {
  label: string;
  value: string;
  options: string[];
  onChange: (v: string) => void;
}) {
  return (
    <Select value={value} onValueChange={onChange}>
      <SelectTrigger size='sm' aria-label={label} className='font-mono'>
        <SelectValue />
      </SelectTrigger>
      <SelectContent>
        {options.map((o) => (
          <SelectItem key={o} value={o} className='font-mono'>
            {o}
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  );
}

/** One entity's field over the simulated steps, against live. */
export default function StepChart({ rows, live }: { rows: Rows; live: Rows }) {
  const { entities, fields } = useMemo(() => axesOf(rows), [rows]);
  const [entity, setEntity] = useState(entities[0] ?? "");
  const [field, setField] = useState(fields[0] ?? "");
  const theme = useTheme((s) => s.theme);
  const option = useMemo(
    () => stepChartOption(stepSeries(rows, live, entity, field), theme),
    [rows, live, entity, field, theme]
  );
  return (
    <div data-testid='decision-candidate-steps'>
      <div className='flex flex-wrap items-center gap-2'>
        <Picker label='Entity' value={entity} options={entities} onChange={setEntity} />
        <Picker label='Field' value={field} options={fields} onChange={setField} />
      </div>
      <EChart option={option} height={260} className='mt-2' />
    </div>
  );
}
