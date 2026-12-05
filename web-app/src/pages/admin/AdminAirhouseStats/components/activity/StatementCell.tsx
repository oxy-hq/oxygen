import { TableCell } from "@/components/ui/shadcn/table";
import { ExpandableText } from "../ExpandableText";

/** A statement's text: mono, two lines, the whole of it on a click. */
export const StatementCell = ({ text }: { text: string | null }) => (
  <TableCell className='min-w-48 max-w-xl whitespace-normal align-top'>
    {text === null ? (
      <span className='text-subtle-foreground'>—</span>
    ) : (
      <ExpandableText text={text} mono data-testid='admin-airhouse-monitor-statement' />
    )}
  </TableCell>
);
