import type { ReactNode } from "react";
import { card } from "@/components/ui/reference/tokens";
import { cn } from "@/libs/shadcn/utils";
import { AdminInfo } from "../../../components/AdminInfo";
import { AdminSectionLabel } from "../../../components/AdminSectionLabel";

/** One titled block of the page: a label, how it is measured behind ⓘ, and its table. */
export const StatsSection = ({
  id,
  title,
  info,
  trailing,
  children
}: {
  id: string;
  title: string;
  info?: ReactNode;
  trailing?: ReactNode;
  children: ReactNode;
}) => (
  <section data-testid={`admin-airhouse-stats-${id}`} className='space-y-2'>
    <AdminSectionLabel trailing={trailing}>
      <span className='inline-flex items-center gap-1'>
        {title}
        {info ? <AdminInfo>{info}</AdminInfo> : null}
      </span>
    </AdminSectionLabel>
    {children}
  </section>
);

/** The bordered box a table sits in. Scrolls sideways on a narrow window. */
export const StatsTableBox = ({
  children,
  className
}: {
  children: ReactNode;
  className?: string;
}) => <div className={cn(card, "overflow-x-auto", className)}>{children}</div>;
