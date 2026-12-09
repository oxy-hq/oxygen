// The production refusal, tested in k6's own runtime: k6 run scripts/load/lib/target.test.js
// (`just load-test` runs it). Exits non-zero if any check fails.
import { check } from "k6";
import { hostOf, isProduction } from "./target.js";

export const options = { iterations: 1, vus: 1, thresholds: { checks: ["rate==1"] } };

const PROD = [
  "app.oxygen-hq.com",
  "api.oxygen-hq.com",
  "oxygen-hq.com",
  "acme.oxygen-hq.com",
  "dev.oxygen-hq.com", // an org called "dev" is still production
  "staging.oxygen-hq.com",
  "acme--store.customer-apps.oxygen-hq.com"
];
const NOT_PROD = [
  "app-dev.oxygen-hq.com",
  "dev-a1--acme--store.customer-apps-dev.oxygen-hq.com",
  "aip.dev.oxy.tech",
  "aip.staging.oxy.tech",
  "127.0.0.1",
  "localhost",
  "notoxygen-hq.com"
];

export default function () {
  for (const h of PROD) check(h, { [`${h} is production`]: (x) => isProduction(x) });
  for (const h of NOT_PROD) check(h, { [`${h} is not production`]: (x) => !isProduction(x) });
  check(null, {
    "hostOf strips scheme and port": () => hostOf("https://App.Oxygen-HQ.com:443/x") === "app.oxygen-hq.com",
    "hostOf keeps an IPv6 literal": () => hostOf("http://[::1]:3000") === "[::1]"
  });
}
