import { cn } from "@/libs/shadcn/utils";
import { ADMIN_TONE } from "../../../components/adminTone";
import { type Meter, meterFigure, meterShare, meterWarns } from "../../podsModel";

/**
 * Four limits a pod runs against, each as name, bar and figure, in columns shared by
 * all four. The bar is ink on a track and takes the warning tone from 90% of its limit.
 * A limit that does not exist has the figure alone.
 */
export const Meters = ({ meters }: { meters: Meter[] }) => (
  <ul className='grid max-w-md grid-cols-[8rem_minmax(5rem,1fr)_auto] gap-x-3 gap-y-1.5 text-xs'>
    {meters.map((meter) => {
      const share = meterShare(meter);
      return (
        <li
          key={meter.id}
          data-testid={`admin-airhouse-monitor-meter-${meter.id}`}
          className='col-span-full grid grid-cols-subgrid items-center'
        >
          <span className='truncate text-muted-foreground'>{meter.label}</span>
          {share === null ? (
            <span aria-hidden />
          ) : (
            // biome-ignore lint/a11y/useSemanticElements: a native <meter> cannot take the console's bar styling
            <div
              role='meter'
              aria-label={meter.label}
              aria-valuemin={0}
              aria-valuemax={meter.max ?? undefined}
              aria-valuenow={meter.value}
              className='h-1.5 bg-muted'
            >
              <div
                className={cn("h-full", meterWarns(meter) ? ADMIN_TONE.warn.dot : "bg-foreground")}
                style={{ width: `${share * 100}%` }}
              />
            </div>
          )}
          <span
            className={cn(
              "text-right tabular-nums",
              meterWarns(meter) ? ADMIN_TONE.warn.text : "text-foreground"
            )}
          >
            {meterFigure(meter)}
          </span>
        </li>
      );
    })}
  </ul>
);
