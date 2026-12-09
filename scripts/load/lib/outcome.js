import { check } from "k6";
import { Rate } from "k6/metrics";

// Three outcomes, not two. The server sheds load on purpose: admission control answers
// 503 with Retry-After when the global ceiling or a tenant's share is full
// (internal-docs/worker-fleet.md). That is the system working, so it is counted apart
// from a failure. A shed rate that climbs is the capacity signal; a failure rate that
// climbs is a bug.
export const shed = new Rate("oxy_shed");
export const failed = new Rate("oxy_failed");

/** Records one response's outcome and returns whether it succeeded. */
export function record(res, name, ok = (r) => r.status >= 200 && r.status < 400) {
  const wasShed = res.status === 503 && Boolean(res.headers["Retry-After"]);
  const good = !wasShed && ok(res);
  shed.add(wasShed, { name });
  failed.add(!wasShed && !good, { name });
  check(res, { [`${name} ok`]: () => good || wasShed });
  return good;
}
