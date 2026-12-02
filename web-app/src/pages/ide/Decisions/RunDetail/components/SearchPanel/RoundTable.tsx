import { CaretDownIcon } from "@phosphor-icons/react";
import type React from "react";
import { useState } from "react";
import { Link } from "react-router-dom";
import { Badge } from "@/components/ui/shadcn/badge";
import { Button } from "@/components/ui/shadcn/button";
import {
  Collapsible,
  CollapsibleContent,
  CollapsibleTrigger
} from "@/components/ui/shadcn/collapsible";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow
} from "@/components/ui/shadcn/table";
import { cn } from "@/libs/shadcn/utils";
import type { DecisionSearchRound } from "@/types/decision";
import { formatNumber } from "../../../format";
import { parameterLabel, roundLine } from "../../../search";
import { useDecisionRoutes } from "../../../useDecisionRoutes";
import { roleLabel } from "../../candidates";

const SHOWN = 12;

type Entry = DecisionSearchRound["entries"][number];

/** What became of an entry in its round: kept on (the top in the last), its role, or cut. */
function outcome(e: Entry, last: boolean, complete: boolean): React.ReactNode {
  if (e.kept) return <Badge variant='secondary'>{last ? "top" : "kept"}</Badge>;
  if (e.role) return <span className='text-xs'>{roleLabel(e.role)}</span>;
  return <span className='text-xs'>{complete ? "cut" : "—"}</span>;
}

/** One ranked candidate: live highlighted, a dropped one dimmed, a stored one linked. */
function RoundRow({
  entry: e,
  rank,
  href,
  outcome
}: {
  entry: Entry;
  rank: number;
  href: string | null;
  outcome: React.ReactNode;
}) {
  const label = parameterLabel(e.parameters);
  return (
    <TableRow
      className={cn(e.candidate === 0 && "bg-muted/40", !e.kept && "text-muted-foreground")}
      data-testid='decision-search-entry'
    >
      <TableCell>{rank}</TableCell>
      <TableCell className='font-mono text-xs'>
        {href ? (
          <Link to={href} className='underline-offset-2 hover:underline'>
            {label}
          </Link>
        ) : (
          label
        )}
        {e.candidate === 0 && <span className='ml-2 font-sans'>(live)</span>}
      </TableCell>
      <TableCell className='text-right'>
        {formatNumber(e.score.value)}
        {!e.score.feasible && <span className='ml-1 text-destructive text-xs'>infeasible</span>}
      </TableCell>
      <TableCell className='text-right'>{e.scenarios_scored}</TableCell>
      <TableCell>{outcome}</TableCell>
    </TableRow>
  );
}

/** One round, collapsed to its line; open, its ranking best first. */
export default function RoundTable({
  runId,
  round,
  index,
  last
}: {
  runId: string;
  round: DecisionSearchRound;
  index: number;
  last: boolean;
}) {
  const routes = useDecisionRoutes();
  const [all, setAll] = useState(false);
  const rows = all ? round.entries : round.entries.slice(0, SHOWN);
  return (
    <Collapsible defaultOpen={last} className='rounded-md border'>
      <CollapsibleTrigger className='group flex w-full items-center justify-between gap-2 px-3 py-2 text-left text-sm hover:bg-muted/40'>
        <span>
          <span className='font-medium'>Round {index + 1}</span>{" "}
          <span className='text-muted-foreground'>{roundLine(round, last)}</span>
        </span>
        <CaretDownIcon
          aria-hidden
          className='size-4 text-muted-foreground transition-transform group-data-[state=open]:rotate-180'
        />
      </CollapsibleTrigger>
      <CollapsibleContent>
        <div className='overflow-x-auto border-t'>
          <Table className='tabular-nums'>
            <TableHeader>
              <TableRow>
                <TableHead className='w-12'>Rank</TableHead>
                <TableHead>Parameters</TableHead>
                <TableHead className='text-right'>Score</TableHead>
                <TableHead className='text-right'>Scenarios</TableHead>
                <TableHead>Outcome</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {rows.map((e, i) => (
                <RoundRow
                  key={e.candidate}
                  entry={e}
                  rank={i + 1}
                  href={e.ordinal !== null ? routes.CANDIDATE(runId, e.ordinal) : null}
                  outcome={outcome(e, last, round.complete)}
                />
              ))}
            </TableBody>
          </Table>
        </div>
        {round.entries.length > SHOWN && (
          <div className='border-t px-3 py-1.5'>
            <Button variant='ghost' size='sm' onClick={() => setAll((v) => !v)}>
              {all ? "Show the first 12" : `Show all ${round.entries.length}`}
            </Button>
          </div>
        )}
      </CollapsibleContent>
    </Collapsible>
  );
}
