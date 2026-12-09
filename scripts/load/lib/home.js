import http from "k6/http";
import { record } from "./outcome.js";
import { authed } from "./session.js";

// An org's homepage, as the web app loads it: the shell and its entry files, then the
// API calls in the waves the browser sends them. Recorded from a real load of
// `/<org>/home` (December 2026, owner of a seeded org); see internal-docs/load-testing.md.
//
// The repeats are real: one load asked for `/api/orgs` four times, the workspace list
// three times, and appearance, assume and agents twice each. They are kept so the test
// sends what browsers send. When the web app stops repeating them, change the counts
// here in the same PR, and the drop shows in the comparison.
const REPEATS = { orgs: 4, workspaces: 3, appearance: 2, assume: 2, agents: 2 };

/**
 * What the homepage journey needs, found once: the org's id and workspace, whether this
 * build serves the web app's files (a local debug build does not), whether the org has a
 * logo, and the art the launcher draws for each app.
 */
export function homeSetup(base, token, orgSlug) {
  const get = (path) => http.get(`${base}${path}`, authed(token, "setup:home"));
  const orgs = asList(get("/api/orgs").json());
  const org = orgs.find((o) => o.slug === orgSlug);
  if (!org) throw new Error(`the load identity is not in org ${orgSlug}`);
  const workspaces = asList(get(`/api/orgs/${org.id}/workspaces`).json());
  if (workspaces.length === 0) throw new Error(`org ${orgSlug} has no workspace`);
  const ws = workspaces[0].id;

  const shell = http.get(`${base}/${orgSlug}/home`, {
    ...authed(token, "setup:home"),
    headers: { ...authed(token, "x").headers, accept: "text/html" }
  });
  const servesShell = shell.status === 200 && shell.body.includes("<html");
  const shellAssets = servesShell
    ? [...shell.body.matchAll(/(?:src|href)="(\/assets\/[^"]+\.(?:js|css))"/g)].map((m) => m[1])
    : [];

  const hasLogo = get(`/api/${ws}/logo`).status === 200;
  const apps = asList(get(`/api/${ws}/custom-apps?verdict=true`).json());
  const art = apps.flatMap((a) =>
    Object.entries(a)
      .filter(([k, v]) => k.endsWith("_url") && k !== "url" && typeof v === "string")
      .map(([, v]) => v)
  );
  return { orgSlug, orgId: org.id, ws, servesShell, shellAssets, hasLogo, art };
}

export function homeLoad(base, token, home) {
  // Each entry is [name, request]; http.batch answers in the order it was asked.
  const req = (name, path, times = 1) =>
    Array.from({ length: times }, () => [name, ["GET", `${base}${path}`, null, authed(token, name)]]);
  const wave = (pairs) => {
    if (pairs.length === 0) return;
    const responses = http.batch(pairs.map(([, r]) => r));
    responses.forEach((res, i) => record(res, pairs[i][0]));
  };

  if (home.servesShell) {
    const html = { ...authed(token, "home:shell") };
    html.headers = { ...html.headers, accept: "text/html" };
    record(http.get(`${base}/${home.orgSlug}/home`, html), "home:shell");
    wave(home.shellAssets.flatMap((a) => req("home:asset", a)));
  }
  wave([
    ...req("home:auth-config", "/api/auth/config"),
    ...req("home:appearance", "/api/me/appearance", REPEATS.appearance),
    ...req("home:user", "/api/user"),
    ...req("home:assume", "/api/assume/current", REPEATS.assume),
    ...req("home:orgs", "/api/orgs", REPEATS.orgs)
  ]);
  wave([
    ...req("home:workspaces", `/api/orgs/${home.orgId}/workspaces`, REPEATS.workspaces),
    ...req("home:meta", `/api/${home.ws}/meta`),
    ...(home.hasLogo ? req("home:logo", `/api/${home.ws}/logo`) : [])
  ]);
  wave([
    ...req("home:apps-verdict", `/api/${home.ws}/custom-apps?verdict=true`),
    ...req("home:notifications", "/api/notifications/unread"),
    ...req("home:agents", `/api/${home.ws}/agents`, REPEATS.agents),
    ...req("home:databases", `/api/${home.ws}/databases`),
    ...req("home:apps", `/api/${home.ws}/custom-apps`),
    ...req("home:vapid", "/api/notifications/vapid-public-key")
  ]);
  wave(home.art.flatMap((path) => req("home:app-art", path)));
}

function asList(body) {
  if (Array.isArray(body)) return body;
  for (const key of ["items", "orgs", "workspaces", "apps"]) {
    if (Array.isArray(body?.[key])) return body[key];
  }
  return [];
}
