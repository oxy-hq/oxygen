// The run's result, in the shape later runs are compared against
// (scripts/load/compare.py): per endpoint, how many, how fast, how many failed or shed.
// Small on purpose. k6's full summary is still written beside it for digging.

const ms = (v) => (v === undefined ? null : Math.round(v * 10) / 10);

export function summarize(data, meta) {
  const values = (key) => data.metrics[key]?.values;
  const endpoints = {};
  for (const name of meta.endpoints) {
    const row = endpointRow(values, name);
    if (row) endpoints[name] = { ...row, budget: meta.budgets?.[name] ?? null };
  }
  const result = { ...runFacts(values, meta), endpoints };
  const out = __ENV.LOAD_OUT || "target/load/latest.json";
  return {
    [out]: `${JSON.stringify(result, null, 2)}\n`,
    [out.replace(/\.json$/, ".k6.json")]: JSON.stringify(data),
    stdout: table(result)
  };
}

/** One endpoint's numbers, or `null` when the run never reached it. */
function endpointRow(values, name) {
  const d = values(`http_req_duration{name:${name}}`);
  if (!d || !d.count) return null;
  return {
    count: d.count,
    p50: ms(d.med),
    p95: ms(d["p(95)"]),
    p99: ms(d["p(99)"]),
    max: ms(d.max),
    failed: rateOf(values(`oxy_failed{name:${name}}`)),
    shed: rateOf(values(`oxy_shed{name:${name}}`))
  };
}

/** What the run was, so a comparison can refuse one of a different shape. */
function runFacts(values, meta) {
  return {
    schema: 1,
    at: new Date().toISOString(),
    target: __ENV.BASE_URL || "http://127.0.0.1:3000",
    commit: __ENV.LOAD_COMMIT || null,
    build: __ENV.LOAD_BUILD || null,
    profile: meta.profile,
    rate: meta.rate,
    journeys: meta.journeys,
    iterations: countOf(values("iterations")),
    dropped_iterations: countOf(values("dropped_iterations")),
    failed: rateOf(values("oxy_failed")),
    shed: rateOf(values("oxy_shed"))
  };
}

const rateOf = (v) => v?.rate ?? 0;
const countOf = (v) => v?.count ?? 0;

function table(r) {
  const head = ["endpoint".padEnd(20), ...COLUMNS.map(([label]) => label.padStart(8))].join(" ");
  const rows = Object.entries(r.endpoints).map(([name, e]) => {
    const over = e.budget !== null && e.p95 >= e.budget ? "  over budget" : "";
    return [name.padEnd(20), ...COLUMNS.map(([, cell]) => cell(e).padStart(8))].join(" ") + over;
  });
  return [
    "",
    `oxy load · ${r.profile} @ ${r.rate}/s · ${r.target}`,
    `iterations ${r.iterations} · dropped ${r.dropped_iterations} · failed ${pct(r.failed)} · shed ${pct(r.shed)}`,
    "",
    head,
    ...rows,
    ""
  ].join("\n");
}

const COLUMNS = [
  ["count", (e) => String(e.count)],
  ["p50 ms", (e) => String(e.p50)],
  ["p95 ms", (e) => String(e.p95)],
  ["p99 ms", (e) => String(e.p99)],
  ["budget", (e) => (e.budget === null ? "-" : String(e.budget))],
  ["failed", (e) => pct(e.failed)],
  ["shed", (e) => pct(e.shed)]
];

const pct = (x) => `${(x * 100).toFixed(1)}%`;
