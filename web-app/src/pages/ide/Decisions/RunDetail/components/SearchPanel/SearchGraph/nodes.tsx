import { Handle, type NodeProps, Position } from "@xyflow/react";
import { cn } from "@/libs/shadcn/utils";
import { GraphNodeCard } from "@/pages/ide/components/semanticGraph";
import { formatNumber } from "../../../../format";
import type { CandidateData, CheckData, GroupData, RoundData } from "./layout";
import { NODE_WIDTH } from "./layout";

/** The candidate whose path is lit: the hovered one, else the pick. */
export interface HoverState extends Record<string, unknown> {
  lit: number | null;
}

function Sides() {
  return (
    <>
      <Handle type='target' position={Position.Left} className='opacity-0' />
      <Handle type='source' position={Position.Right} className='opacity-0' />
    </>
  );
}

function outcome(d: CandidateData): { text: string; tone: string } {
  if (!d.feasible) return { text: "infeasible", tone: "text-destructive" };
  if (d.last)
    return d.kept
      ? { text: "top", tone: "text-info" }
      : { text: "not top", tone: "text-muted-foreground" };
  return d.kept
    ? { text: "kept", tone: "text-info" }
    : { text: "cut", tone: "text-muted-foreground" };
}

export function CandidateNode({ data }: NodeProps) {
  const d = data as CandidateData & HoverState;
  const live = d.role === "baseline";
  const o = outcome(d);
  const onPath = d.lit === d.candidate;
  return (
    <div data-testid='decision-search-node'>
      <Sides />
      <GraphNodeCard
        width={NODE_WIDTH}
        selected={onPath}
        dimmed={!onPath && !(d.kept && d.last)}
        className={cn("rounded-md", d.ordinal === null && "cursor-default", live && "bg-muted/60")}
      >
        <div className='flex items-center justify-between gap-2 text-xs'>
          <span className='font-medium tabular-nums'>
            #{d.rank} <span className='text-muted-foreground'>of {d.of}</span>
          </span>
          <span className={cn("font-medium", o.tone)}>
            {live ? "live · " : ""}
            {d.pick ? "pick" : o.text}
          </span>
        </div>
        <div className='flex flex-wrap gap-x-2 font-mono text-xs' title={d.label}>
          {d.label.split(", ").map((p) => (
            <span key={p}>{p}</span>
          ))}
        </div>
        <div className='text-muted-foreground text-xs tabular-nums'>
          score {formatNumber(d.score)}
        </div>
      </GraphNodeCard>
    </div>
  );
}

export function GroupNode({ data }: NodeProps) {
  const d = data as GroupData;
  return (
    <div>
      <Sides />
      <div
        className={cn(
          "flex items-center rounded-md border border-dashed px-3 py-2 text-xs",
          d.fate === "cut" ? "text-muted-foreground" : "bg-card"
        )}
        style={{ width: NODE_WIDTH }}
      >
        {d.fate === "cut"
          ? `${d.count} cut here`
          : `${d.count} other${d.count === 1 ? "" : "s"} kept`}
      </div>
    </div>
  );
}

export function RoundNode({ data }: NodeProps) {
  const d = data as RoundData;
  return (
    <div style={{ width: NODE_WIDTH }} className='text-xs'>
      <div className='font-semibold text-sm'>Round {d.index + 1}</div>
      <div className='text-muted-foreground'>
        on {d.scenarios} scenarios · {d.line}
      </div>
    </div>
  );
}

export function CheckNode({ data }: NodeProps) {
  const d = data as CheckData;
  return (
    <div>
      <Sides />
      <div
        className='rounded-md border border-success/50 bg-success/10 px-3 py-2 text-xs'
        style={{ width: NODE_WIDTH }}
      >
        <div className='font-medium'>Checked against live</div>
        <div className='text-muted-foreground'>
          on {d.checked} fresh scenarios the search never saw
        </div>
      </div>
    </div>
  );
}
