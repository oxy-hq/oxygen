import type { ReactNode } from "react";
import { AdminInfo } from "../../../components/AdminInfo";

/** The chart's title on the left, and the point the reader is on at the right. */
export const ChartHeader = ({
  id,
  title,
  info,
  readout
}: {
  id: string;
  title: string;
  info?: ReactNode;
  readout: string;
}) => (
  <figcaption className='flex min-h-5 flex-wrap items-baseline justify-between gap-x-3'>
    <span className='flex items-center gap-1.5 font-medium text-xs'>
      {title}
      {info ? <AdminInfo>{info}</AdminInfo> : null}
    </span>
    <span
      data-testid={`admin-airhouse-monitor-chart-${id}-readout`}
      className='text-muted-foreground text-xs tabular-nums'
    >
      {readout}
    </span>
  </figcaption>
);
