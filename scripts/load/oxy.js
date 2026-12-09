// Oxy's load test: four journeys a real deployment serves, driven by one profile.
//
//   k6 run scripts/load/oxy.js                          # smoke, local stack on :3000
//   PROFILE=load k6 run scripts/load/oxy.js             # the baseline run, 25 journeys/s
//   just load load                                      # the same, through the recipe
//
// Environment (all optional):
//   BASE_URL         backend origin (default http://127.0.0.1:3000; `just load` reads
//                    .oxy-dev/state.json). Non-local needs LOAD_ALLOW_HOST too.
//   PROFILE          smoke | load | stress | soak (lib/profiles.js; default smoke)
//   RATE             journeys per second across the mix (default 25)
//   JOURNEYS         comma list to run only some: homeLoad,appVisit,appQuery,staffConsole
//   PERSONA          dev-login persona (default staff, who owns the local org)
//   APP              <org>/<slug> of the app (default local/oxy-starter, which
//                    `oxy dev seed` publishes); its org is also the homepage's
//   BUDGETS          off to report p95 budgets without failing on them (a debug build)
//   OXY_TOKEN        session for a deployment, where dev-login does not exist
//   LOAD_OUT         where the summary JSON goes (default target/load/latest.json)
//
// What each journey is, the budgets, and why: internal-docs/load-testing.md.

import { sleep } from "k6";
import http from "k6/http";
import { appSetup, appUse, appVisit as openApp } from "./lib/app.js";
import { BUDGETS, ENDPOINTS } from "./lib/budgets.js";
import { homeLoad as loadHome, homeSetup } from "./lib/home.js";
import { record } from "./lib/outcome.js";
import { scenarioFor } from "./lib/profiles.js";
import { authed, signIn } from "./lib/session.js";
import { summarize } from "./lib/summary.js";
import { baseUrl } from "./lib/target.js";

// The mix. Custom apps and the homepage are most of what people do; staff reads are a
// small share. Weights sum to 1, so RATE is the total journeys per second.
const JOURNEYS = {
  // An org member landing on their homepage: the web app's shell and ~25 API calls.
  homeLoad: { exec: "homeLoad", weight: 0.3 },
  // Someone opening a custom app: its shell, files, identity call and health.
  appVisit: { exec: "appVisit", weight: 0.4 },
  // Someone using it: the three screens' warehouse queries (the data plane).
  appQuery: { exec: "appQuery", weight: 0.25 },
  // Staff on the admin console.
  staffConsole: { exec: "staffConsole", weight: 0.05 }
};

const profile = __ENV.PROFILE || "smoke";
const rate = Number(__ENV.RATE || 25);
const enforceBudgets = profile === "load" && __ENV.BUDGETS !== "off";
const chosen = (__ENV.JOURNEYS || Object.keys(JOURNEYS).join(","))
  .split(",")
  .map((s) => s.trim())
  .filter(Boolean);
for (const name of chosen) {
  if (!JOURNEYS[name]) throw new Error(`unknown journey ${name}: one of ${Object.keys(JOURNEYS)}`);
}

export const options = {
  scenarios: Object.fromEntries(
    chosen.map((name) => [name, scenarioFor(profile, JOURNEYS[name], rate)])
  ),
  thresholds: thresholds(),
  summaryTrendStats: ["avg", "min", "med", "p(90)", "p(95)", "p(99)", "max", "count"],
  setupTimeout: "60s"
};

function thresholds() {
  const t = {};
  // k6 reports a tag's numbers only for a metric a threshold names, so every endpoint
  // gets one: its p95 budget when budgets are enforced, an always-true one otherwise.
  for (const name of ENDPOINTS) {
    t[`http_req_duration{name:${name}}`] = [enforceBudgets ? `p(95)<${BUDGETS[name]}` : "max>=0"];
    t[`oxy_failed{name:${name}}`] = ["rate>=0"];
    t[`oxy_shed{name:${name}}`] = ["rate>=0"];
  }
  // Failures are bugs at any load. Under stress, abort once the system is clearly past
  // its limit: the step the run stopped in is the result.
  const abort = profile === "stress";
  t.oxy_failed = [{ threshold: "rate<0.01", abortOnFail: abort, delayAbortEval: "30s" }];
  if (abort) {
    t.http_req_duration = [{ threshold: "p(95)<5000", abortOnFail: true, delayAbortEval: "30s" }];
  }
  return t;
}

export function setup() {
  const base = baseUrl();
  const token = signIn(base, __ENV.PERSONA || "staff");
  const app = appSetup(base, token, __ENV.APP || "local/oxy-starter");
  const home = chosen.includes("homeLoad") ? homeSetup(base, token, app.org) : null;
  return { base, token, app, home };
}

export function homeLoad(ctx) {
  loadHome(ctx.base, ctx.token, ctx.home);
  think();
}

export function appVisit(ctx) {
  openApp(ctx.base, ctx.token, ctx.app);
  think();
}

export function appQuery(ctx) {
  appUse(ctx.base, ctx.token, ctx.app);
  think();
}

export function staffConsole(ctx) {
  const { base, token } = ctx;
  record(http.get(`${base}/api/user`, authed(token, "api:user")), "api:user");
  record(
    http.get(`${base}/api/customer-apps?order=name&limit=50&offset=0`, authed(token, "api:apps-list")),
    "api:apps-list"
  );
  record(
    http.get(`${base}/api/customer-apps/fleet-health`, authed(token, "api:fleet-health")),
    "api:fleet-health"
  );
  think();
}

// A short pause inside an iteration only shapes concurrency; the arrival rate is set by
// the executor, so this does not lower the load.
function think() {
  sleep(0.2 + Math.random() * 0.3);
}

export function handleSummary(data) {
  return summarize(data, { profile, rate, journeys: chosen, endpoints: ENDPOINTS, budgets: BUDGETS });
}
