import http from "k6/http";
import { record } from "./outcome.js";
import { authed } from "./session.js";

// The custom app: opening it, and using it. The app is `local/oxy-starter` unless APP
// says otherwise, which `oxy dev seed` publishes and whose queries read the seeded demo
// table, so every run reads the same rows.

/** What the app journeys need, read from the app's own shell, as the app reads it. */
export function appSetup(base, token, appRef) {
  const [org, slug] = appRef.split("/");
  const appPath = `/customer-apps/${org}/${slug}/`;
  const shell = http.get(`${base}${appPath}`, authed(token, "setup:app-shell"));
  if (shell.status !== 200) {
    throw new Error(`${appPath} answered ${shell.status}. Is ${org}/${slug} published?`);
  }
  // The app's identity is injected into its shell at serve time (window.__OXY_APP__).
  const project = /"projectId"\s*:\s*"([^"]+)"/.exec(shell.body);
  if (!project) throw new Error(`${appPath} carries no __OXY_APP__.projectId`);
  const assets = [...shell.body.matchAll(/(?:src|href)="(assets\/[^"]+)"/g)].map((m) => m[1]);
  return { org, appPath, projectId: project[1], assets };
}

/** Someone opening the app: the shell, its files together, the identity call, health. */
export function appVisit(base, token, app) {
  record(http.get(`${base}${app.appPath}`, authed(token, "app:html")), "app:html");
  const batch = http.batch(
    app.assets.map((a) => ["GET", `${base}${app.appPath}${a}`, null, authed(token, "app:asset")])
  );
  for (const res of batch) record(res, "app:asset");
  record(
    http.get(`${base}/api/projects/${app.projectId}/shell-context`, authed(token, "app:shell-context")),
    "app:shell-context"
  );
  record(http.get(`${base}${app.appPath}health`, authed(token, "app:health")), "app:health");
}

// The starter app's three screens, each one query, verbatim from its bundle.
const KPI_SQL = `SELECT COUNT(DISTINCT Store) AS stores,
 ROUND(SUM(Weekly_Sales) / 1e6, 1) AS total_sales_musd,
 ROUND(AVG(Weekly_Sales)) AS avg_weekly_sales
FROM oxymart`;
const TOP_STORES_SQL = `SELECT Store, ROUND(SUM(Weekly_Sales) / 1e6, 2) AS sales_musd
FROM oxymart GROUP BY Store ORDER BY sales_musd DESC LIMIT 10`;
const storeSql = (store) => `SELECT CASE WHEN Holiday_Flag = 1 THEN 'Holiday' ELSE 'Regular' END AS week_kind,
 COUNT(*) AS weeks,
 ROUND(AVG(Weekly_Sales)) AS avg_weekly_sales,
 ROUND(SUM(Weekly_Sales) / 1e6, 2) AS sales_musd
FROM oxymart
WHERE Store = ${store}
GROUP BY 1
ORDER BY 1`;

/**
 * Someone using the app: the overview, the store ranking, then one store. The store
 * varies by iteration, as visitors pick different ones, so a result cache keyed on the
 * SQL text cannot answer every request from one entry.
 */
export function appUse(base, token, app) {
  const store = 1 + Math.floor(Math.random() * 10);
  for (const [name, sql] of [
    ["query:kpi", KPI_SQL],
    ["query:top-stores", TOP_STORES_SQL],
    ["query:store", storeSql(store)]
  ]) {
    const res = http.post(
      `${base}/api/projects/${app.projectId}/query`,
      JSON.stringify({ sql, database: __ENV.DATABASE || "local" }),
      authed(token, name, { headers: { "content-type": "application/json" } })
    );
    record(res, name);
  }
}
