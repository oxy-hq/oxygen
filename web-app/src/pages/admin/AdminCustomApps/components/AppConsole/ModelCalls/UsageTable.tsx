import { formatCount, relativeTime } from "@/pages/admin/utils";
import type { AppLlmUsage } from "@/types/apps";
import { costLabel } from "./format";

const HEAD = ["Function", "Environment", "Calls", "Failed", "Est. cost", "Last call"];

/** One row per function and environment, busiest first (the server's order). */
export const UsageTable = ({ rows }: { rows: AppLlmUsage["by_function"] }) => (
  <table className='w-full text-left text-xs' data-testid='model-calls-table'>
    <thead className='text-muted-foreground'>
      <tr className='border-border/60 border-b'>
        {HEAD.map((h) => (
          <th key={h} className='py-1 pr-3 font-semibold'>
            {h}
          </th>
        ))}
      </tr>
    </thead>
    <tbody>
      {rows.map((r) => (
        <tr
          key={`${r.function_name}|${r.environment}`}
          data-testid={`model-calls-row-${r.function_name}-${r.environment}`}
        >
          <td className='py-1 pr-3 font-mono'>{r.function_name}</td>
          <td className='py-1 pr-3'>{r.environment}</td>
          <td className='py-1 pr-3'>{formatCount(r.calls)}</td>
          <td className='py-1 pr-3'>{formatCount(r.failed_calls)}</td>
          <td className='py-1 pr-3'>{costLabel(r.cost_usd)}</td>
          <td className='py-1 text-muted-foreground'>{relativeTime(r.last_called_at)}</td>
        </tr>
      ))}
    </tbody>
  </table>
);
