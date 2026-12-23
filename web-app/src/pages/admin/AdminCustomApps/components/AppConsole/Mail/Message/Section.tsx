import type { ReactNode } from "react";
import { eyebrow } from "@/components/ui/reference/tokens";

/** One part of an open message, under its small label. */
export const Section = ({
  id,
  title,
  children
}: {
  id: string;
  title: string;
  children: ReactNode;
}) => (
  <section className='flex flex-col gap-1.5' data-testid={`apps-console-mail-sheet-${id}`}>
    <h4 className={eyebrow}>{title}</h4>
    {children}
  </section>
);

export const Fact = ({
  label,
  testId,
  children
}: {
  label: string;
  testId: string;
  children: ReactNode;
}) => (
  <>
    <dt className='text-muted-foreground'>{label}</dt>
    <dd className='min-w-0 break-words' data-testid={testId}>
      {children}
    </dd>
  </>
);
