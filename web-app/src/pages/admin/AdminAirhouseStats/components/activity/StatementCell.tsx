import type { ReactNode } from "react";
import { TableCell } from "@/components/ui/shadcn/table";
import { ExpandableText } from "../ExpandableText";

/**
 * A statement's text: mono, two lines, the whole of it on a click. `children` sit
 * under it, for what is known about this statement and not about the others.
 */
export const StatementCell = ({
  text,
  children
}: {
  text: string | null;
  children?: ReactNode;
}) => (
  <TableCell className='min-w-48 max-w-xl whitespace-normal align-top'>
    {text === null ? (
      <span className='text-subtle-foreground'>—</span>
    ) : (
      <ExpandableText text={text} mono data-testid='admin-airhouse-monitor-statement' />
    )}
    {children}
  </TableCell>
);
