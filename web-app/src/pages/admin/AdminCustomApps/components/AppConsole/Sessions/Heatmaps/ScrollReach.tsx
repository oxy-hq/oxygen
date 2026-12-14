import { AdminTrendBars } from "@/pages/admin/components/AdminTrendBars";

/**
 * How far down the screen people got: ten bars, the share of visits that got past each
 * tenth of the page. A drop between two bars is where people stop reading.
 */
export const ScrollReach = ({ reach, reports }: { reach: number[]; reports: number }) => (
  <div className='flex flex-col gap-1.5'>
    <AdminTrendBars
      testId='admin-app-heatmap-scroll'
      emptyLabel='No visit reported how far it scrolled.'
      points={
        reports > 0
          ? reach.slice(0, 10).map((share, i) => {
              const pct = Math.round(share * 100);
              return { day: `${(i + 1) * 10}%`, value: pct, detail: `${pct}% of visits` };
            })
          : []
      }
    />
    {reports > 0 ? (
      <p className='text-muted-foreground text-xs'>
        % of visits that got this far down the page · {reports.toLocaleString()}{" "}
        {reports === 1 ? "visit" : "visits"} measured
      </p>
    ) : null}
  </div>
);
