import type { ReactNode } from "react";
import { card } from "@/components/ui/reference/tokens";
import { cn } from "@/libs/shadcn/utils";
import { AdminInfo } from "../../components/AdminInfo";
import { AdminSectionLabel } from "../../components/AdminSectionLabel";

/** One titled block of a page: a label, how it is measured behind ⓘ, and its content. */
export const MonitorSection = ({
  id,
  title,
  info,
  trailing,
  children
}: {
  /** Keys the test id. */
  id: string;
  title: string;
  info?: ReactNode;
  trailing?: ReactNode;
  children: ReactNode;
}) => (
  <section data-testid={`admin-airhouse-monitor-section-${id}`} className='space-y-2'>
    <AdminSectionLabel trailing={trailing}>
      <span className='inline-flex items-center gap-1'>
        {title}
        {info ? <AdminInfo>{info}</AdminInfo> : null}
      </span>
    </AdminSectionLabel>
    {children}
  </section>
);

/** The bordered box a table sits in. Scrolls sideways when the window is narrow. */
export const MonitorTableBox = ({
  children,
  className
}: {
  children: ReactNode;
  className?: string;
}) => <div className={cn(card, "overflow-x-auto", className)}>{children}</div>;
