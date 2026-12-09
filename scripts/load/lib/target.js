// Where a load run points, and the refusal that keeps it off production.
//
// A load test is a write to someone's evening: it fills connection pools, the task
// queue and the shared Airhouse plane that every tenant reads through. So the target is
// opt-in twice. A local stack (loopback, *.localhost) runs as-is. Anything else must be
// named again in LOAD_ALLOW_HOST, exactly, and a production host is refused even then.
// See internal-docs/load-testing.md, "Where it runs".

const LOCAL = /^(localhost|127\.0\.0\.1|\[::1\]|[a-z0-9-]+\.localhost)$/;

// Production is every host under oxygen-hq.com (the app, the API, each org subdomain,
// each custom-app host), except the dev deployment's two, named exactly: an org could be
// called "dev" or "staging", so no pattern on the label is safe.
const DEV_UNDER_PROD_DOMAIN = /^app-dev\.oxygen-hq\.com$|\.customer-apps-dev\.oxygen-hq\.com$/;

/** The base URL with no trailing slash, after the two checks. Throws on refusal. */
export function baseUrl() {
  const raw = (__ENV.BASE_URL || "http://127.0.0.1:3000").replace(/\/+$/, "");
  const host = hostOf(raw);
  if (LOCAL.test(host)) return raw;
  if (isProduction(host)) {
    throw new Error(`refusing ${host}: production is never a load-test target`);
  }
  if (__ENV.LOAD_ALLOW_HOST !== host) {
    throw new Error(
      `refusing ${host}: a non-local target must also be named in LOAD_ALLOW_HOST=${host}`
    );
  }
  return raw;
}

export function isProduction(host) {
  const underProd = host === "oxygen-hq.com" || host.endsWith(".oxygen-hq.com");
  return underProd && !DEV_UNDER_PROD_DOMAIN.test(host);
}

export function hostOf(url) {
  const m = /^https?:\/\/(\[[^\]]+\]|[^/:]+)/.exec(url);
  if (!m) throw new Error(`BASE_URL is not an http(s) URL: ${url}`);
  return m[1].toLowerCase();
}
