# store_sales: the Customer R pilot template

A world for daily net sales per store. It holds no customer data: every `<...>` token is
filled in the customer's own repo.

## Placeholders

| Token | Fill with |
| --- | --- |
| `<store_dimension>` | the store entity dimension |
| `<business_date>` | the business-date time dimension |
| `<timezone>` | the monitor's effective `timezone:` (UTC when it sets none), spelled the same |
| `<chain_dimension>` | the dimension the group-level checks pool over (the `group:`) |
| `<hours_traded_measure>` | the auxiliary hours-traded measure |
| `<net_sales_measure>` | the net-sales measure: the target's `actual:` and the producer's `from:` in `store_sales.dynamic.yml`, and `ACTUAL` in `store_sales.world.ts`; the monitor's `measure` must be this member, spelled the same |

## The monitor it scores

The world scores the per-store revenue monitor (`record_forecasts: true`). A monitor row routes
into the world only when every line holds; otherwise its record tasks accept 0 rows and the
report FAILs with "no scores". The pilot runbook (step 2) repeats this table.

| Monitor (`.monitor.yml`) | World (`store_sales.dynamic.yml`) | If not, the rows skip as |
| --- | --- | --- |
| **One** monitor with `group_by: <store_dimension>`, the same member spelling | `grain.entity: <store_dimension>` | `filtered_series` |
| **No** fixed `filters:` on that monitor (a filter adds a second dimension to every row) | (the entity is the only dimension) | `filtered_series` |
| `timezone:` identical to `<timezone>`, as an IANA name. A link name is a different zone here (`US/Pacific` is not `America/Los_Angeles`). With no `timezone:` the monitor is UTC, so `<timezone>` must then be `UTC` | `grain.timezone: <timezone>` | `grain_mismatch` |
| `granularity: day`. A week monitor passes the backfill route's check but its rows do not route; a month monitor cannot record at all | `grain.step: day` | `grain_mismatch` |
| `measure: <net_sales_measure>` | `from: { net_sales: <net_sales_measure> }` and `actual: <net_sales_measure>` | `no_target` |
| `time_dimension: <business_date>` | `grain.time: <business_date>` | (nothing skips, but the forecast and the actual describe different days) |

## Params

- `closed_dates`: comma-separated `YYYY-MM-DD` the whole chain was closed. Default `""`.
- `min_hours`: a store-day with fewer hours traded than this is a partial day. Default `4`.

## Observation rules

`observe` applies the first rule that fits: a null actual is `missing`; a step past
`settledThrough` is `unsettled`; a date in `closed_dates`, or zero hours traded, is `closed`;
fewer than `min_hours` hours is `right` (`[y, +inf)`); anything else is `exact`. Without the
auxiliary measure only `closed_dates` applies.

## Rebuild `world.js`

`world.js` is the committed bundle of `store_sales.world.ts`, so the Rust tests need no Node.
After editing the `.ts`, rebuild it from the repo root:

```sh
pnpm --dir sdk/typescript exec esbuild "$PWD/crates/airdynamic/api/pilot/store_sales/store_sales.world.ts" \
  --bundle --format=esm --platform=neutral --sourcemap=inline --sources-content=false \
  --outfile="$PWD/crates/airdynamic/api/pilot/store_sales/world.js"
```

The `store_sales_bundle_is_fresh` test in `sdk/cli` fails when the file is out of date.
Publish with `oxyc airdynamic publish`, which bundles the same way.

## Frozen bars

`bars.json` holds the pilot's acceptance bars per horizon (design Call 67: spike h = 1, 7, 14, that
is Airdynamic horizons 0, 6, 13; plus or minus 2 points WAPE and 3 points coverage; `vwe` stands for
WAPE). It is frozen and changes only with review. Check a world against it with
`oxyc airdynamic report <world> --backfill --bars crates/airdynamic/api/pilot/store_sales/bars.json`:
it prints PASS or FAIL per bar and exits 1 on any FAIL. The bars file says `"backfill": true`, so it
reads backfill scores whether or not `--backfill` is given.
