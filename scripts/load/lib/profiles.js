// How hard each journey is driven. Every profile is an *open* model (arrival-rate
// executors): requests arrive at a set rate whether or not the last ones finished, the
// way real users do. A closed model (N users in a loop) slows its own arrivals when the
// server slows, which hides exactly the queueing a load test exists to find.
//
// `rate` is iterations per second of one journey; each journey's own weight scales it,
// so `RATE=10` with the default weights is a realistic mix, not ten of everything.

const MINUTE = 60;

export const PROFILES = {
  // Does every journey work at all? One iteration a second, briefly. Run it first, and
  // in CI against a fresh stack: a failure here is a broken script or a broken route.
  smoke: (rate) => ({
    executor: "constant-arrival-rate",
    rate: Math.max(1, Math.round(rate / 10)),
    timeUnit: "1s",
    duration: "30s",
    preAllocatedVUs: 5,
    maxVUs: 20
  }),

  // Expected traffic, held long enough to read a steady p95. The baseline profile.
  load: (rate) => ({
    executor: "ramping-arrival-rate",
    startRate: 0,
    timeUnit: "1s",
    preAllocatedVUs: Math.max(10, rate * 2),
    maxVUs: Math.max(50, rate * 10),
    stages: [
      { target: rate, duration: "1m" },
      { target: rate, duration: `${5 * MINUTE}s` },
      { target: 0, duration: "30s" }
    ]
  }),

  // Past expected traffic in steps until something gives: the run aborts on its own
  // thresholds (see `stressThresholds`), and the step it aborted in is the answer. Only
  // worth running once `load` has a baseline to compare against.
  stress: (rate) => ({
    executor: "ramping-arrival-rate",
    startRate: rate,
    timeUnit: "1s",
    preAllocatedVUs: rate * 4,
    maxVUs: rate * 40,
    stages: [1, 2, 4, 6, 8, 10].map((x) => ({ target: rate * x, duration: "2m" }))
  }),

  // Expected traffic for an hour: leaks (connections, memory, the task queue) show as a
  // slope, not a spike.
  soak: (rate) => ({
    executor: "constant-arrival-rate",
    rate,
    timeUnit: "1s",
    duration: "60m",
    preAllocatedVUs: Math.max(10, rate * 2),
    maxVUs: Math.max(50, rate * 10)
  })
};

/** The k6 scenario for one journey, scaled by its weight in the mix. */
export function scenarioFor(profile, journey, rate) {
  const make = PROFILES[profile];
  if (!make) throw new Error(`unknown PROFILE ${profile}: one of ${Object.keys(PROFILES)}`);
  const scaled = Math.max(1, Math.round(rate * journey.weight));
  return { ...make(scaled), exec: journey.exec, tags: { journey: journey.exec } };
}
