import type { ReactNode } from "react";

/** One labelled line of a person's access: a quiet label, then what they hold. */
export const AccessRow = ({
  label,
  children,
  "data-testid": testId
}: {
  label: string;
  children: ReactNode;
  "data-testid"?: string;
}) => (
  <div className='flex gap-3 text-xs' data-testid={testId}>
    <div className='w-28 shrink-0 text-subtle-foreground'>{label}</div>
    <div className='min-w-0 flex-1'>{children}</div>
  </div>
);
