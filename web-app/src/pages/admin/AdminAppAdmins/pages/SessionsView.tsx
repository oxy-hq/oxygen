import { ClockCounterClockwiseIcon } from "@phosphor-icons/react";
import { Card, CardContent } from "@/components/ui/shadcn/card";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow
} from "@/components/ui/shadcn/table";
import { useAssumeHistory } from "@/hooks/api/access/useAssumeHistory";
import type { AssumeSession } from "@/types/adminAssume";
import { AdminAsync } from "../../components/AdminAsync";
import { AdminEmptyState } from "../../components/AdminEmptyState";
import { AdminLoadMore } from "../../components/AdminLoadMore";
import { outcomeText, sessionOutcome } from "../sessionOutcome";

const SessionRow = ({ session, now }: { session: AssumeSession; now: Date }) => {
  const outcome = sessionOutcome(session, now);
  return (
    <TableRow data-testid={`admin-sessions-row-${session.id}`}>
      <TableCell className='font-mono text-xs'>{session.actor_email}</TableCell>
      <TableCell className='text-xs'>{session.org_name ?? session.org_id}</TableCell>
      <TableCell className='max-w-xs whitespace-pre-wrap break-words text-xs'>
        {session.reason}
      </TableCell>
      <TableCell className='text-muted-foreground text-xs tabular-nums'>
        {new Date(session.started_at).toLocaleString()}
      </TableCell>
      <TableCell className='text-xs' data-testid='admin-sessions-outcome'>
        {outcomeText(outcome)}
      </TableCell>
    </TableRow>
  );
};

/** The assume-role log, newest first: who acted as an owner of which org, why, and how it ended. */
export function SessionsView() {
  const history = useAssumeHistory();
  const now = new Date();
  return (
    <div data-testid='admin-sessions'>
      <AdminAsync
        query={history}
        noun='sessions'
        rows={4}
        isEmpty={() => history.items.length === 0}
        empty={
          <AdminEmptyState icon={ClockCounterClockwiseIcon} title='No assume-role sessions yet.' />
        }
      >
        {() => (
          <Card>
            <CardContent className='p-0'>
              <Table>
                <TableHeader>
                  <TableRow>
                    <TableHead>Who</TableHead>
                    <TableHead>Organization</TableHead>
                    <TableHead>Reason</TableHead>
                    <TableHead>Started</TableHead>
                    <TableHead>Ended</TableHead>
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {history.items.map((session) => (
                    <SessionRow key={session.id} session={session} now={now} />
                  ))}
                </TableBody>
              </Table>
              <AdminLoadMore list={history} noun='session' />
            </CardContent>
          </Card>
        )}
      </AdminAsync>
    </div>
  );
}
