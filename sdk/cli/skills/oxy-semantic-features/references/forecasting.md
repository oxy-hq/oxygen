# Forecasting

Oxygen's forecaster handles trend, a seasonal cycle, gaps and a prediction band,
and refuses when the history cannot support a forecast. It is reached two ways,
with the same model behind both: `useProjection` for a curve on a screen, and the
`projection` input of a decision model ([decisions.md](decisions.md)) for a
choice.

## `useProjection`: a curve with a band

```tsx
import { useProjection } from "@oxy-hq/sdk";

const { data, loading, error } = useProjection({
  roots: ["orders.total_revenue"],        // measures, as `view.measure`
  time_dimension: "orders.order_date",
  period: ["2025-09-01", "2026-08-31"],   // the HISTORY to fit, inclusive
  granularity: "day",                     // "day" (default) | "week" | "month"
  horizon: 30                             // buckets ahead, 1 to 365
});

for (const s of data?.series ?? []) {
  if (s.refusal) continue;                // show the sentence, not a line
  s.history;                              // [{ date, value }]
  s.forecast;                             // [{ date, point, lower, upper }]
}
```

- `series` holds the roots **and every measure downstream of them** in the metric
  tree. Pick yours with `series.find((s) => s.measure === "orders.total_revenue")`.
- `lower` / `upper` are a 95% prediction interval **for that one bucket**. `null`
  means the spread is unknown: draw no band, never a zero-width one.
- **End `period` on the last complete day.** The forecast starts one bucket after
  the last one with data, and a half-finished today is fitted as a real, bad day.
- One request is one warehouse query. Change it when the window changes, not on
  every keystroke; pass `null` to stay idle.
- `instance: { entity: "store", key: "42" }` narrows to one row of a semantic
  entity. That is one query per item, so for hundreds of items use a decision
  model, which reads them all at once.
- Omit `seasonality`. It then follows the `.monitor.yml` entry on the same
  measure, time dimension and granularity, else 7 days / 4 weeks / 12 months.
  Pass it only for a cycle nobody has declared.
- It has no option for out-of-stock days or events. When those matter, use a
  decision model's `projection` input ([decisions.md](decisions.md)).

## How much history it needs

The forecaster wants 8 seasonal cycles of **measured** buckets (2 for monthly):

| Granularity | Default cycle | Minimum |
| --- | --- | --- |
| day | 7 days | **56 days** |
| week | 4 weeks | 32 weeks |
| month | 12 months | 24 months |
| hour (decision models only) | fitted on daily totals | 56 days of hours |

A longer declared cycle raises it. That is the floor, not a target: ask for a
year of days when it exists.

**A refusal is an answer, not an error.** `useProjection` still answers 200; the
series has `forecast: []` and a `refusal`:

> only 21 measured bucket(s) of history, need 56 — a forecast off a shorter window
> extrapolates the series' opening ramp

Show that sentence. Do not draw a flat line, fall back to an average, or pad the
history to get past it. `data.projection_note` says why when **every** series
came back empty. An unknown measure is a 404 and a `horizon` outside 1 to 365 is
a 400; those are bugs in the request.

A decision run is stricter: **one** item under the floor fails the whole run,
with "… usable bucket(s) of history (after censoring) is under the fit floor of
56 …" in `run.error`. Leave new items out with `entities.filter`, and handle them
by hand until they have the history.

**A missing day means different things.** `useProjection` treats a day with no
row as a gap: it is filled from the same weekday and does not count toward the
minimum. A decision input treats it as a real **0**. For an item that sells a few
times a week, `useProjection` therefore reads high; have the measure return a row
with 0 on days nothing sold.

## Daily bands do not add up

For a measure that adds up over days, such as units sold, expected demand over the
next 7 days is the 7 `point` values added. **Do not add the `lower` or `upper`
values.** That is the range where every single day
comes in at its worst at once, so the result is far too wide, and safety stock
sized from it is far too big. Assuming the days are unrelated (square root of the
sum of squares) errs the other way: a bad day is often followed by another.

- For a week's total: project with `granularity: "week"`. The band is then on the
  weekly total (needs 32 weeks).
- For any other span, or per item: carry a running total in a decision model.
  Each scenario is a whole path of days, so the percentiles of the total are
  right. The [restock template](../templates/restock.decision.yml) does it with
  `cum_demand`; read it back with
  `ctx.math.detail(runId, { candidate: 0, field: "state.cum_demand" })`, where
  the row at `t = 6` holds p5 / p50 / p95 of 7 days' demand for each item.

The same holds inside a policy: add up the point forecast (`forecast.demand`),
not its daily percentiles (`forecast["demand.p95"]`).
