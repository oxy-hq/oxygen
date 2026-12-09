import http from "k6/http";
import { hostOf } from "./target.js";

const LOCAL = /^(localhost|127\.0\.0\.1|\[::1\]|[a-z0-9-]+\.localhost)$/;

/**
 * A session token, fetched once in `setup()` and shared by every virtual user.
 *
 * Locally that is `GET /api/auth/dev-login?as=<persona>` (internal-docs/dev-sign-in.md),
 * which mints exactly the session a real sign-in mints. A deployment has no dev-login, so
 * the token comes from OXY_TOKEN: a short-lived agent token or a session from
 * `oxyc login`, never a person's long-lived one pasted into a shell history.
 */
export function signIn(base, persona) {
  if (__ENV.OXY_TOKEN) return __ENV.OXY_TOKEN;
  if (!LOCAL.test(hostOf(base))) {
    throw new Error("a deployment needs OXY_TOKEN; dev-login only exists on a local stack");
  }
  // LOAD_EMAIL signs in as that address instead of a persona: a release build resolves
  // personas only on debug builds, and serves dev-login to the emails it was booted with
  // (scripts/load/stack/compose.yml, OXY_DEV_LOGIN_EMAILS).
  const who = __ENV.LOAD_EMAIL
    ? `email=${encodeURIComponent(__ENV.LOAD_EMAIL)}`
    : `as=${encodeURIComponent(persona)}`;
  const res = http.get(`${base}/api/auth/dev-login?${who}`, {
    tags: { name: "setup:dev-login" }
  });
  if (res.status !== 200) {
    throw new Error(
      `dev-login (${who}) answered ${res.status}: ${res.body}. Is the stack up and seeded (just up)?`
    );
  }
  return res.json("token");
}

/** Request params carrying the session both ways the server reads it. */
export function authed(token, name, extra = {}) {
  return {
    ...extra,
    headers: {
      authorization: `Bearer ${token}`,
      cookie: `oxy_session=${token}`,
      ...(extra.headers || {})
    },
    tags: { name, ...(extra.tags || {}) }
  };
}
