---
name: oxy-semantic-features
description: >-
  Use when an app, agent or analysis on Oxy must do more than query a measure:
  predict demand, forecast sales, orders or usage per day, decide when to
  reorder, how much to order, safety stock, par levels or staffing, explain why a
  number moved, find where the upside is, run a what-if, catch unusual days, or
  test whether a change worked. Read it BEFORE writing a moving average, a
  regression, an alert threshold, a reorder formula or a before/after comparison:
  Oxygen ships these on top of the semantic model. Says which one fits, what the
  model must declare first, and how to call it: `useProjection`, decision models
  (`.decision.yml`, `ctx.math`, `oxyc decision`), `useBaseline` / `usePredict`,
  `useExplain`, `useOpportunity`, `.monitor.yml` and `oxyc experiments`. Not for
  writing views and measures (`oxy-semantic-modeling`).
---

# What Oxygen does with a semantic model

Once a number is a **measure**, Oxygen can forecast it, explain it, simulate it,
watch it and test changes to it. **Check this table before writing any of that
yourself.** A hand-made version misses the refusals that make these safe to act
on, and will disagree with what the rest of Oxygen shows for the same measure.

| The question | Use | Read |
| --- | --- | --- |
| What was it? | `useSemanticQuery` | `oxy-custom-apps` |
| What will it be over the next days or weeks? | **Forecast**: `useProjection` | [references/forecasting.md](references/forecasting.md) |
| How much should we order, and when? How many staff? Any choice that depends on uncertain demand | **Decision model**: `.decision.yml` + `ctx.math` | [references/decisions.md](references/decisions.md) |
| What happens downstream if this measure moves by X? | **What-if**: `useBaseline` + `usePredict` | below |
| Why did it move between two periods? | **Explain**: `useExplain` | below |
| What moves it? | **Drivers**: `useSensitivity` | below |
| Which segments lag, and what is the gap worth? | **Opportunity**: `useOpportunity` | below |
| Tell me when it looks wrong | **Anomaly monitor**: `.monitor.yml` | below |
| Did the change we made cause this? | **Experiment**: `oxyc experiments` | `oxy-experiments` |

Three that are easy to mix up:

- **Forecast or decision?** A forecast says what is likely. If someone will act
  on it and being wrong costs more one way than the other, that is a decision.
- **What-if or decision?** A what-if passes one change through the metric tree
  and gives one number per measure. A decision model plays out many possible
  futures day by day, with stock, delays and limits.
- **Explain or experiment?** Explain shows where a move came from. Only an
  experiment shows what **caused** it. Never report a before/after difference, an
  explain result or a driver fitted from history as proof that a change worked.

## They work together

A restaurant or store reorder app, end to end:

1. **Model** daily units per item, with a row for days nothing sold and an
   in-stock flag (`oxy-semantic-modeling`).
2. **Forecast** on the screen, so people see the demand they are ordering for.
3. **Decide** with a restock decision model; save its order as a suggestion a
   person approves.
4. **Backtest** the decision on a past window before anyone relies on it.
5. **Test** the new ordering rule in some stores and not others with an
   experiment. An experiment's measured effect can then be written onto the
   semantic model's driver, where what-ifs and decisions (`source: measured`)
   read it.
6. **Monitor** stock-outs and waste, so a drift shows up without anyone looking.

Take the steps the request needs, not all six.

## What the model must have first

| Feature | Needs |
| --- | --- |
| Everything here | The number as a measure, and a `type: date` or `datetime` dimension on its view |
| Forecast, monitor | History: 8 seasonal cycles (56 days of daily data; 24 months of monthly) |
| Decision | The same history **per item**, and a topic that lists the items. For stock: one row per item per day, with an in-stock flag |
| Drivers, what-if | `drivers:` on the measures, or measures built from others with `{{view.measure}}`. Nothing declared, nothing moves |
| One store or item (`instance`) | A primary `entity` for it, joined to the measure's view |
| Experiment | Units to compare (stores, items), and an automation that makes the change |

If something is missing, **add it to the model** rather than working around it in
app code. `useTimeDimensions()` lists the date dimensions each view offers.

## Rules for all of them

- **A refusal is the answer.** Too little history, a driver that cannot be sized,
  a design that cannot detect the effect: each comes back as a sentence saying
  why. Show the sentence. Never replace it with 0, a flat line or an average.
- **They suggest; a person decides.** A forecast or decision changes nothing by
  itself. An experiment does switch things once it is registered and live.
- **One warehouse query or more per call.** Call when the period changes, not on
  every keystroke; pass `null` to a hook to keep it idle. `usePredict` runs no
  query and can follow a slider.
- **Hooks run in the browser** inside `<OxyAppProvider>`. `ctx.math` runs in an
  Oxy Function.

## What-if

```tsx
const baseline = useBaseline({
  roots: ["marketing.ad_spend"],
  time_dimension: "orders.order_date",
  period: ["2026-08-01", "2026-08-31"]
});
const whatIf = usePredict([{ measure: "marketing.ad_spend", delta: 5000 }], {
  values: baseline.data?.values,
  coefficients: baseline.data?.fitted     // unfiltered, refusals included
});
// whatIf.data?.impacts: [{ measure, estimated_delta, confidence, path, lag }]
```

- **Always pass `values` and `coefficients`.** Without them a driver that
  declares no `coefficient` moves nothing.
- `delta` is in the measure's own units over the period: `5000`, not `5%`.
- `confidence: "unquantifiable"` comes with `estimated_delta: 0`, and the 0 means
  **unknown**. Show "can't size this", not "no effect".
- A measure missing from `impacts` was not reached, or its driver could not be
  sized. `baseline.data.fitted[].refusal` says why.
- A coefficient fitted from history is a correlation. One measured by an
  experiment is better.
- To draw the what-if over time, scale each `useProjection` point by
  `1 + estimated_delta / baseline value`, starting `lag` later.

## Why it moved, what moves it, where the upside is

```tsx
const why = useExplain({
  target: "orders.net_revenue",
  time_dimension: "orders.order_date",
  current_period: ["2026-08-01", "2026-08-31"],
  previous_period: ["2026-07-01", "2026-07-31"]
});
// target_delta, coverage (share explained), nodes (the breakdown), warnings

const upside = useOpportunity({
  target: "orders.net_revenue",
  time_dimension: "orders.order_date",
  period: ["2026-06-01", "2026-08-31"]
});
// dimensions[].segments[]: { segment, current_value, benchmark, gap, upside }

const drivers = useSensitivity("orders.net_revenue");   // ranked drivers
```

- Compare periods of the same length and the same mix of weekdays, both finished.
- `useExplain` can run many queries and is cut off at 45 seconds. Run it on a
  click, not on page load.
- Show `coverage` and `warnings` with the breakdown. A low coverage means most of
  the move is not explained.
- `useOpportunity` compares each segment with the 75th percentile of its peers;
  `statistic` picks another benchmark. The upside is what matching it would be
  worth, not a forecast. `skipped_dimensions` says what was left out and why.
- In a chat, an analytics agent does the same with its own tools
  (`oxy-agents`).

## Anomaly monitors

One `.monitor.yml` at the workspace root. It uses the same forecaster: a day
outside its expected range, by enough, lands in the Insights Inbox.

```yaml
timezone: America/Los_Angeles
freshness: 1d                       # ignore days newer than this; late data is not a drop
schedule: { daily: "0 6 * * *" }    # without it nothing scans by itself
monitors:
  - measure: orders.net_revenue
    label: Daily revenue
    time_dimension: orders.order_date
    granularity: day
    lookback_days: 365              # default 90
    sensitivity: medium             # low (5σ), medium (3σ), high (2σ)
    direction: decrease             # default both
    group_by: orders.store_id       # one monitor per store
```

- A series with under 8 seasonal cycles is not scanned, and the current
  unfinished period is left out. Both are silent by design.
- A cycle declared here (`seasonality`, in buckets) is also what `useProjection`
  uses for the same measure, so the two agree.
- There is **no app hook** for the inbox. An agent reads it with its anomaly
  tools; a program with a token uses the SDK's `AnomaliesClient`.

## Experiments

`oxyc experiments` drafts, prices, registers and reads a controlled test: the
change goes to some units and not others over the same days. Follow
`oxy-experiments`. Two things to know when choosing it:

- **Plan it before the change ships.** Assigning stores at random beforehand gives
  the strong answer. For a change that already happened, `retrospective` gives an
  exploratory one, labelled as not registered in advance.
- **Pricing** says the smallest effect a design could detect. If that is bigger
  than the effect you hope for, change the design; do not run it and read noise.

## Read next

| File | Read it when |
| --- | --- |
| [references/forecasting.md](references/forecasting.md) | Drawing or using a forecast: `useProjection`, how much history, what a refusal looks like, zero days, and why daily bands must not be added up |
| [references/decisions.md](references/decisions.md) | Ordering, stock, staffing or any choice under uncertain demand: the demand input, out-of-stock days, known events, publishing with `oxyc decision`, running with `ctx.math`, traps |
| [templates/restock.decision.yml](templates/restock.decision.yml), [templates/restock.decision.ts](templates/restock.decision.ts) | Starting a decision model: a working restock example with lead time, open orders and case packs |
