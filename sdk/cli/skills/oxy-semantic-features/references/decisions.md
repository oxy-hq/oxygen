# Decisions: choose under uncertain demand

Use a decision model when the cost of a choice depends on demand nobody knows
yet, over several days: how much to order and when, safety stock, days of cover,
staff per hour. Do not compute it from a forecast curve in the browser: `point ×
lead time + a guess at safety stock` skips what the model exists to weigh, the
cost of running out against the cost of holding.

`<name>.decision.yml` describes the items, the uncertain inputs, the stock (or
staff) mechanics, the settings to tune and the goal. The engine simulates each
candidate setting over the same few hundred possible futures and reports which
does best. **It only suggests**: it places no order and changes no setting.

Start from [templates/restock.decision.yml](../templates/restock.decision.yml) and
its module [templates/restock.decision.ts](../templates/restock.decision.ts): lead
time, open orders, case packs, safety stock and days of cover, per item.

The demand input is the same forecaster `useProjection` uses, per item. The
minimum history and what a refusal looks like are in
[forecasting.md](forecasting.md):

```yaml
inputs:
  demand:
    source: projection
    measure: inventory_daily.units_sold
    time_dimension: day             # a member of the measure's view
    lookback: 365                   # optional; default 56 days + the horizon
    floor: 0                        # no negative demand
    fit_only_when: in_stock         # out-of-stock days are not low demand
    censored: per_entity_nearest
    regressors: [item_events.promo] # known in advance
```

Other sources: `empirical` replays observed values (lead times), `forecast`
takes a forecast the customer already has, `custom` calls the module's `sampler`.

### Out-of-stock days

Sales on a day the shelf was empty are not demand. Fitted as they are, they teach
the model that demand is low, it orders less, and it runs out again.

- **`fit_only_when`** names a segment or boolean dimension of the measure's view
  that is true when the reading is real (in stock, open). Other days are left out
  of the fit.
- It must sit on a **snapshot view: one row per item per day**, sold or not. On a
  sales-transactions view, an in-stock day with no sale has no row, is read as
  masked, and the forecast comes out too high.
- **`censored`** says what one item's masked day does to the others. The default,
  `group`, drops that day from the random draw for every item; with many items
  almost no day is left, since something is always out of stock. **For a per-item
  stock flag use `per_entity_nearest`**, which keeps the day for the items that
  could sell. It is refused without `fit_only_when`.
- Masked days do not count toward the 56, so an item that is often out of stock
  can be refused: raise `lookback`.
- Check `run.input_notes.demand`: `fitted_without_censoring: true` means no mask
  was applied, and `observable_steps` far below `history_steps` means the mask
  removed most of the history.

### Known events

`regressors` lists measures that are known for the **future** as well as the
past: a promotion calendar, holidays, booked catering, a weather forecast. Each
is read per item, so its view needs the item key, and its time dimension defaults
to the same name as the input's. A missing day is 0.

- The rows for the coming days must already be in the warehouse. A promotion
  nobody has entered is forecast as no promotion.
- It learns from past events. One that never happened in the history has no
  effect, whatever its future value.
- Best for things that are 0 on most days. A value that is rarely 0 has its
  effect understated.
- Check the learned effect in `run.input_notes.demand.regressors` (0.5 = +50% per
  unit).
- Only a `projection` input takes them.

## Ship it, then run it from the app

1. Put `<name>.decision.yml` and its module in the **workspace** repository and
   push. A decision belongs to no app. A file that does not compile does not fail
   the push; starting it answers `DecisionNotFound`.
2. Publish the module, once that version of the file has compiled:

   ```bash
   oxyc decision publish decisions/restock.decision.yml --workspace <id>  # to staging
   oxyc decision builds restock --workspace <id>                          # what each environment serves
   oxyc decision promote restock --workspace <id>                         # to production; --build <id> rolls back
   ```

   A run refuses a build made from another version of the file, so **republish
   after every edit to the `.decision.yml`**, not only after editing the module.
   These three are the only `oxyc decision` commands: none starts a run.
3. In `oxy-app.json`, list the decision and open the capability on the function:

   ```json
   {
     "decisions": { "restock": { "levers": ["safety_days", "cover_days"] } },
     "functions": { "reorder": { "route": true, "decisions": { "enabled": true } } }
   }
   ```

   `levers` are the settings this app owns; one owner per environment.
4. Start a run, and read it on a later call. A run can take minutes and outlives
   the function, so **never wait for it inside one invocation**:

```ts
// Start: find better settings, or apply the ones in use.
const search = await ctx.math.optimize("restock", { parameters: live });
const { runId } = await ctx.math.simulate("restock", {
  mode: "evaluate",
  candidates: [live],        // { safety_days: 2, cover_days: 7 }
  detail: true               // keep what it did for each item
});

// Later: poll by id, or take the newest finished one.
const run = await ctx.math.run(runId);  // run.run.status, run.run.error
const last = await ctx.math.latestRun("restock", { mode: "evaluate" });

// Today's order per item: the action at step 0. Candidate 0 is the baseline.
const { rows } = await ctx.math.detail(runId, { candidate: 1, field: "actions.order" });
const today = rows.filter((r) => r.t === 0).map((r) => ({ item: r.entity, qty: r.quantiles.p50 }));
```

- Statuses: `queued`, `running`, then `done`, `partial` (out of time, some
  results), `failed` (`run.run.error`) or `cancelled`.
- `detail` returns at most 10 000 rows, one per item per day per field. Check
  `truncated`, and filter by `entity` when there are many items.
- The usual shape is a scheduled function that starts the run at night and
  another that reads `latestRun` in the morning and saves the suggested orders
  for a person to approve.
- For `optimize`, take the candidate with `role: "top"` and the lowest `ordinal`.
  None means nothing met the constraints; say so. Its `score.value` reads high,
  because it was picked on those scenarios; quote `score.holdout` and
  `vs_baseline`.
- `ctx.math.run` and `detail` return **every** item and location, whoever is
  asking. Apply `ctx.user.reach` before showing them.
- A setting tuned per item is `per_entity: true` in the file. Those are the ones
  `ctx.math.setLiveParameters` stores (production only); keep a shared setting in
  the app's own store and pass it as `parameters` or a candidate, as above.
- **Backtest before anyone acts on it.** `ctx.math.simulate(name, { mode:
  "backtest", window: { start, end } })` replays a past window, at most the
  horizon long, on what really happened. It needs the file's `backtest:` block,
  and loaders that honour `opts.asOf`.

## Traps

| Symptom | Cause |
| --- | --- |
| `DecisionsCapabilityMissing` | The function's own `"decisions": { "enabled": true }` is missing. The top-level block is not enough, in staging and sandboxes too |
| `DecisionNotFound` | The app's build does not list the decision, or the file did not compile |
| The run fails asking to publish | No build in this environment, or the file changed since. Republish |
| It orders again what is already on its way | Units in transit start **empty**. Pass open orders in, as the template does |
| Everything runs out near the end of the horizon | Orders cannot arrive after the last day. Make the horizon several lead times long and judge the early days |
| Forecast too low, keeps running out | Out-of-stock days fitted as low demand. Add `fit_only_when` |
| Forecast too high for slow items | `fit_only_when` on a transactions view, or `useProjection` on a measure with no row on zero days |
| `` `Math.random` `` throws in a policy | Use `batch.random(row)` |
