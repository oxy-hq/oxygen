import { describe, expect, it, vi } from "vitest";
import type { ModelCheck } from "../check/check-model.js";
import { type Changes, checkOf, instead, shopWith } from "../made-up.js";
import { beside, wrapped } from "./layout.js";
import { reportOf } from "./report.js";

// Colours are looked up once, when the module that makes them is read.
vi.hoisted(() => {
  process.env.NO_COLOR = "1";
});

const APP = "apps/order-plan/page/main.js";
const STOCK = "semantics/views/stock_on_hand.view.yml";
const SALES = "semantics/views/item_sales.view.yml";

const renamed = { [STOCK]: instead("- name: units_on_hand", "- name: on_hand") };
const less = { [SALES]: instead("expr: units\n", "expr: units - returned\n") };

const saidOf = async (change: Changes, live?: Changes, more: Partial<ModelCheck> = {}) =>
  reportOf({ ...(await checkOf(change, live)), ...more }).split("\n");

/** What was found, without the head and the end that every report has. */
async function foundIn(...check: Parameters<typeof saidOf>): Promise<string[]> {
  const lines = await saidOf(...check);
  // Places stand at the end of a line, as far to the right as the terminal is wide.
  const found = lines.slice(lines.indexOf("") + 1, lines.lastIndexOf(""));
  return found.map((line) => line.replace(/(\S) {3,}(\S)/, "$1 | $2"));
}

describe("the report", () => {
  it("is this when a field is gone that a screen asks for", async () => {
    expect((await saidOf(renamed)).join("\n")).toBe(`\
This branch against origin/main: 1 view changed, 1 app asks 4 questions (0.1 s)

Will fail
  Order plan                                                         apps/order-plan/page/main.js:47
    asks for \`stock_on_hand.units_on_hand\`: no such field in \`stock_on_hand\`
    did you mean \`stock_on_hand.on_hand\`?

In the data model, every other number that an app asks for is worked out as before.
Every question could be read.
Not checked: 1 SQL text that the apps write themselves, what monitors, agents, automations, the
  metric tree and the world model ask, and the warehouse's own columns and types.`);
  });

  it("says so when nothing is wrong, and what it cannot know", async () => {
    const change = { [SALES]: instead("Units sold.", "What was sold.") };
    expect((await saidOf(change, {}, { sqlTexts: 0 })).slice(2)).toEqual([
      "This branch breaks no question that an app asks the data model.",
      "In the data model, every number that an app asks for is worked out as before.",
      "Every question could be read.",
      "Not checked: what monitors, agents, automations, the metric tree and the world model ask, and the",
      "  warehouse's own columns and types."
    ]);
  });

  it("names the SQL of this branch that it does not follow beside what it does not check", async () => {
    const path = "workflows/refresh.automation.yml";
    const lines = await saidOf({ [path]: "sql_query: INSERT INTO shop.item_sales SELECT 1" });
    expect(lines.slice(-4, -2)).toEqual([
      "Not checked: SQL that fills tables, in files that this branch changes:",
      `  ${path}`
    ]);
  });

  it("names the app that has to wait, all that it waits for, and the SQL that must run", async () => {
    const more =
      "  - name: days\n    type: count\n  - name: most\n    type: max\n    expr: units\n";
    const { waiting } = await checkOf({
      [SALES]: instead("  - name: net_sales", `${more}  - name: net_sales`),
      [APP]: instead('["item_sales.units_sold"]', '["item_sales.days", "item_sales.most"]')
    });
    const withSql = waiting.map((each) => ({ ...each, runFirst: ["sql/b.sql", "sql/a.sql"] }));
    expect(await foundIn({}, {}, { waiting: withSql })).toEqual([
      "Ship the data model first",
      "  Order plan | apps/order-plan/page/main.js:39",
      "    asks for `item_sales.days`, `most`: only this branch has them",
      "    then run sql/b.sql, then sql/a.sql"
    ]);
  });

  it("says how long to keep what the build that is live asks for", async () => {
    const change = { ...renamed, [APP]: instead("units_on_hand", "on_hand") };
    expect(await foundIn(change)).toEqual([
      "Fails until the new build is live",
      "  Order plan | apps/order-plan/page/main.js:47",
      "    asks for `stock_on_hand.units_on_hand`: no such field in `stock_on_hand` any more",
      "    did you mean `stock_on_hand.on_hand`?",
      "    keep it in the data model until then: the build of origin/main asks for it",
      "",
      "Ship the data model first",
      "  Order plan | apps/order-plan/page/main.js:47",
      "    asks for `stock_on_hand.on_hand`: only this branch has it"
    ]);
    // That alone is enough not to call the branch fine.
    const alone = await saidOf(change, {}, { waiting: [] });
    expect(alone.join("\n")).not.toContain("breaks no question");
  });

  it("shows what changed the way a diff does, and who reads it", async () => {
    const reader = "    → Order plan · main.js: not touched by this branch";
    expect(await foundIn(less)).toEqual([
      "Reads a number you changed",
      "  units_sold | semantics/views/item_sales.view.yml:22",
      "    units_sold  - units",
      "                + units - returned",
      reader
    ]);
    const changed = (await checkOf(less)).changed.map((each) => ({ ...each, why: [] }));
    const same = "    the words are as before, but not what they stand for";
    expect((await foundIn({}, {}, { changed })).slice(2)).toEqual([same, reader]);
  });

  it("puts readers that this branch does not touch first, and does not list all of a change", async () => {
    const { apps, changed } = await checkOf(less);
    const [change] = changed;
    const [place] = change?.at ?? [];
    const [said] = change?.why ?? [];
    if (!change || !place || !said) throw new Error("no change");
    const mine = { name: "Bids", slug: "bids", dir: "apps/bids" };
    const at = [{ ...place, app: mine, fields: ["item_sales.net_sales"] }, place];
    const why = ["a", "b", "c", "d", "e", "f"].map((name) => ({ ...said, path: `${name}.sql` }));
    const lines = await foundIn(
      {},
      {},
      {
        apps: [{ ...mine, questions: 1, untouched: false }, ...apps],
        changed: [{ ...change, at, why, runAgain: ["x/a.sql"] }]
      }
    );
    expect(lines.slice(-4)).toEqual([
      "    and more in c.sql, d.sql and 2 more",
      "    → Order plan · main.js: not touched by this branch, reads units_sold",
      "    → Bids · main.js: reads net_sales",
      "    shows once this has run: x/a.sql"
    ]);
  });

  it("puts what the platform refuses as a whole before all else, with those who ask for it", async () => {
    const change = {
      [STOCK]: instead("units_on_hand\n    type: sum", "units_on_hand\n    type: boolean")
    };
    const file = [
      "  semantics/views/stock_on_hand.view.yml:24",
      "    the measure `units_on_hand` of type `boolean` cannot be read",
      "    → asked by Order plan"
    ];
    const title = "The platform will refuse this data model, and keep the live one";
    expect(await foundIn(change)).toEqual([title, ...file]);
    expect((await saidOf(change)).join("\n")).not.toMatch(/breaks no question|as before/);
    const already = "The platform refuses the data model of origin/main already";
    expect(await foundIn({}, change)).toEqual([already, ...file]);
  });

  it("does not hold against this branch what is so already, and tells what it repairs", async () => {
    const back = { [STOCK]: instead("- name: on_hand", "- name: units_on_hand") };
    expect(await foundIn({}, renamed)).toEqual([
      "Fails on origin/main already (`--json` says why)",
      "  asks for `stock_on_hand.units_on_hand` | apps/order-plan/page/main.js:47"
    ]);
    expect(await saidOf({}, renamed)).toContain(
      "This branch breaks no question that an app asks the data model."
    );
    expect(await foundIn(back, renamed)).toEqual([
      "Fixed by this branch",
      "  Order plan asks for `stock_on_hand.units_on_hand`: no such field in `stock_on_hand`",
      "    apps/order-plan/page/main.js:47"
    ]);
  });

  it("gives a line to each fault that is no news, and says where the app asks for it", async () => {
    const [fault] = (await checkOf(renamed)).willFail;
    const [place] = fault?.at ?? [];
    if (!fault || !place) throw new Error("no fault");
    const old = { ...fault, already: true, file: { path: "a.view.yml", line: 7 } };
    const at = [{ ...place, path: "apps/bids/src/App.tsx", line: 9 }, place];
    const other = { ...old, about: "view" as const, asked: ["bids"], at };
    expect((await foundIn({}, {}, { willFail: [old, other] })).slice(1)).toEqual([
      "  asks for `stock_on_hand.units_on_hand` | apps/order-plan/page/main.js:47",
      "  asks the view `bids` | apps/bids/src/App.tsx:9"
    ]);
  });

  it("shows no more than a few places of one fault", async () => {
    const [fault] = (await checkOf(renamed)).willFail;
    const [place] = fault?.at ?? [];
    if (!fault || !place) throw new Error("no fault");
    const at = Array.from({ length: 6 }, (_, line) => ({ ...place, line: line + 1 }));
    const lines = await foundIn({}, {}, { willFail: [{ ...fault, at }] });
    expect(lines.filter((line) => line.includes("main.js"))).toHaveLength(3);
    expect(lines).toContain("  and 3 more places");
  });

  it("names the places that it could not read, and does not call them read", async () => {
    const [place] = (await checkOf(renamed)).willFail.flatMap(({ at }) => at);
    const lines = await saidOf({}, {}, { partly: place ? [place] : [], unread: ["a/broken.js"] });
    expect(lines.slice(-5, -2)).toEqual([
      "2 places could not be read in full, and may ask for more:",
      "  Order plan  apps/order-plan/page/main.js:47",
      "  a/broken.js"
    ]);
    expect(lines).not.toContain("Every question could be read.");
    const [, , , , line] = await saidOf({}, {}, { unreached: ["a/late.js"] });
    expect(line).toBe("Not read, as no import was found that leads there: a/late.js");
  });

  it("names the joins that the numbers are as before with only if they find one row", async () => {
    const join = { name: "c", path: "sql/a.sql", line: 4, isGone: false };
    const endOf = async (many: number, change: Changes = {}) => {
      const onTrust = Array.from({ length: many }, () => join);
      const lines = await saidOf(change, {}, { onTrust });
      return lines.slice(lines.lastIndexOf("") + 2, lines.indexOf("Every question could be read."));
    };
    expect(await endOf(1)).toEqual([
      "In the data model, every number that an app asks for is worked out as before if this join finds one",
      "  row at most:",
      "  `c`  sql/a.sql:4"
    ]);
    // Of the one that changed, all is said above.
    expect(await endOf(0, less)).toEqual([]);
    const many = await endOf(5, less);
    expect(many[0]).toMatch(/every other number .* if these joins/);
    expect(many.slice(4)).toEqual(["  `c`  sql/a.sql:4", "  and 2 more"]);
    const gone = await saidOf({}, {}, { onTrust: [{ ...join, isGone: true }] });
    expect(gone).toContain("  `c`  sql/a.sql:4 on origin/main, gone now");
  });

  it("says what is missing where there is no data model, or none any more", async () => {
    const none = { "config.yml": undefined };
    expect(await saidOf(none, none)).toEqual([
      "There is no data model here: no folder of this repository has a config.yml and semantics/."
    ]);
    const gone = await saidOf(none);
    expect(gone[0]).toContain("origin/main: no data model any more, 1 app asks 4 questions");
    expect(gone).toContain("    asks the topic `stock`: there is no such topic");
    const first = await saidOf({ "config.yml": shopWith().read("config.yml") }, none);
    expect(first[0]).toContain("origin/main: a first data model, 1 app asks 4 questions");
    for (const lines of [gone, first]) expect(lines.join()).not.toContain("as before");
  });
});

describe("what the report says of the two versions", () => {
  const headOf = async (more: Partial<ModelCheck>, change: Changes = {}) => {
    const lines = await saidOf(change, {}, more);
    return lines.slice(0, lines.indexOf(""));
  };

  it("counts what differs, the apps that ask nothing, and the commits it took in", async () => {
    const other = { name: "Notes", slug: "notes", dir: "apps/notes" };
    expect(await headOf({ others: [other, other], behind: 1 })).toEqual([
      "This branch against origin/main: the same data model, 1 of 3 apps asks 4 questions (0.1 s)",
      "1 newer commit on origin/main taken in; no merge was made"
    ]);
    const [first] = await headOf({}, { "config.yml": instead("airhouse_managed", "duckdb") });
    expect(first).toContain("origin/main: config.yml changed, 1 app asks");
  });

  it("says how old the live version is that it knows, and whose lines it took", async () => {
    const fetched = new Date(Date.now() - 3 * 86_400_000 - 60_000).toISOString();
    expect((await headOf({ fetched, clashes: ["a.yml", "b.yml"] })).slice(1)).toEqual([
      "origin/main is as it was 3 days ago; `git fetch` brings what is live now",
      "your side is taken where git cannot merge the two: a.yml, b.yml"
    ]);
    expect(await headOf({ fetched, against: "HEAD~1" })).toHaveLength(1);
    const [, short] = await headOf({ start: undefined });
    expect(short).toContain("this clone does not hold the commit your branch began at");
  });
});

describe("a line of the report", () => {
  it("goes on below when it is too long, a little further in, and keeps code in one piece", () => {
    const [first, second] = wrapped(
      `${"word ".repeat(17)}refuses \`AS MATERIALIZED\` here`,
      "    "
    );
    expect(first?.length).toBeLessThanOrEqual(100);
    expect(second).toBe("      `AS MATERIALIZED` here");
    const screens = Array.from({ length: 12 }, (_, at) => `screen ${at}`).join(", ");
    expect(beside(screens, "a.ts:1").slice(-2)).toEqual([
      "    9, screen 10, screen 11",
      "  a.ts:1"
    ]);
  });
});
