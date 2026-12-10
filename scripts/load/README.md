# Load tests (k6)

```bash
just up                  # a local stack, seeded
just load                # smoke: every journey once a second or so, 30 s
just load load           # the baseline profile at 25 journeys/s
just load-baseline load  # keep that run as this machine's baseline
just load-test           # the harness's own tests
```

`oxy.js` is the entry; `lib/` holds the target check (production is refused), sign-in,
outcomes (ok / shed / failed), profiles and the summary; `lib/budgets.js` is the p95 standard; `compare.py` diffs a run with a
baseline; `stack/` boots the load environment CI runs against (`stack/up.sh <image>`), and
`baselines/<env>/` holds its committed baselines. What each journey covers, where it may run and how to read a regression:
[internal-docs/load-testing.md](../../internal-docs/load-testing.md).

Trend over time: https://grafana-ci.ops.oxy.tech ("Oxy load tests"); `push.py` sends each CI run there.
