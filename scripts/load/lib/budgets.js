// The standard: each endpoint's p95 budget, in milliseconds, under the `load` profile.
//
// A comparison with a baseline (compare.py) only says whether a change made things worse.
// A budget says whether the result is good enough at all, so a slow endpoint stays a
// failure even after its slowness has been recorded as the baseline. Budgets are for a
// release build (the dedicated environment); a local debug build is not held to them
// (`BUDGETS=off`, which `just load` sets on a local target).
//
// Tighten a budget in the PR that makes it reachable, never loosen one to turn a run
// green: say why in the PR instead. Every endpoint a journey tags must be listed here,
// because this list is also what the summary reports.

const STATIC = 100; // bytes off a cache: app shell, assets, art, health
const READ = 250; // one row or a small list from Postgres
const LIST = 500; // a list that joins or fans out
const QUERY = 1000; // a warehouse query through the data plane

export const BUDGETS = {
  // Opening a custom app.
  "app:html": STATIC,
  "app:asset": STATIC,
  "app:health": STATIC,
  "app:shell-context": READ,
  // The app asking the warehouse, one query per screen.
  "query:kpi": QUERY,
  "query:top-stores": QUERY,
  "query:store": QUERY,
  // An org's homepage, in the order the web app asks.
  "home:shell": STATIC,
  "home:asset": STATIC,
  "home:auth-config": READ,
  "home:appearance": READ,
  "home:user": READ,
  "home:assume": READ,
  "home:orgs": READ,
  "home:workspaces": READ,
  "home:meta": READ,
  "home:logo": STATIC,
  "home:notifications": READ,
  "home:vapid": READ,
  "home:apps": LIST,
  "home:apps-verdict": LIST,
  "home:agents": LIST,
  "home:databases": LIST,
  "home:app-art": STATIC,
  // Staff on the admin console.
  "api:user": READ,
  "api:apps-list": LIST,
  "api:fleet-health": READ
};

export const ENDPOINTS = Object.keys(BUDGETS);
