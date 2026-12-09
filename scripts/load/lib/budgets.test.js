// Every request name a journey tags has a budget: k6 reports a name's numbers only when a
// threshold names it, and the thresholds come from BUDGETS, so a name missing there would
// vanish from the summary without an error. k6 run scripts/load/lib/budgets.test.js
import { check } from "k6";
import { BUDGETS } from "./budgets.js";

export const options = { iterations: 1, vus: 1, thresholds: { checks: ["rate==1"] } };

// open() reads files only in the init context, relative to this script.
const SOURCES = ["../oxy.js", "./app.js", "./home.js"].map((f) => [f, open(f)]);
const NAME = /"((?:home|app|query|api):[a-z-]+)"/g;

export default function () {
  const used = new Set();
  for (const [file, text] of SOURCES) {
    for (const m of text.matchAll(NAME)) {
      used.add(m[1]);
      check(m[1], { [`${m[1]} (${file}) has a budget`]: (n) => n in BUDGETS });
    }
  }
  check(used, { "the journeys tag at least one name": (u) => u.size > 0 });
  for (const name of Object.keys(BUDGETS)) {
    check(name, { [`budget ${name} is tagged by a journey`]: (n) => used.has(n) });
  }
}
