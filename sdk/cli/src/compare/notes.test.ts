import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, realpathSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { beforeAll, describe, expect, it } from "vitest";
import { refusal } from "../local-app/answers.js";
import type { DataCall } from "../local-app/calls.js";
import { comparedWith, FEWER, ORDERS } from "./made-up-walk.js";
import { aboveAll, notesOn } from "./notes.js";
import type { Both } from "./shapes.js";
import type { Answers, Told } from "./told.js";
import type { VersionPair } from "./versions.js";
import type { Found, ScreenWalk, Walk } from "./walk.js";

const ask = (name: string) => ({ kind: "function", name }) as DataCall;

/** What the two versions were told, with what is special about it. */
const toldOf = ({
  answers,
  ...more
}: Partial<Omit<Told, "answers">> & { answers?: Partial<Answers> } = {}): Told => ({
  answers: {
    sources: [async () => undefined, async () => undefined],
    asked: () => [[], []],
    askedByOne: () => [[], []],
    inVain: () => [],
    ...answers
  },
  otherCode: [],
  gaps: () => [],
  close: async () => undefined,
  ...more
});

describe("what a reader has to know besides the numbers", () => {
  let root: string;
  let versions: VersionPair;
  let same: Walk;
  const write = (file: string, text: string) => {
    mkdirSync(dirname(join(root, file)), { recursive: true });
    writeFileSync(join(root, file), text);
  };
  /** All that is said besides what changed in the code. */
  const besides = (told: Told, walk: Partial<Walk> = {}) =>
    notesOn(join(root, "app"), versions, told, { ...same, ...walk }).filter(
      (note) => !/changed and no number did|^the data model changed/.test(note)
    );

  beforeAll(async () => {
    root = realpathSync(mkdtempSync(join(tmpdir(), "oxyc-notes-")));
    const git = (...args: string[]) => {
      const who = ["-c", "user.name=Test", "-c", "user.email=test@example.com"];
      return spawnSync("git", [...who, ...args], { cwd: root, encoding: "utf8" }).stdout.trim();
    };
    git("init", "-qb", "main");
    write("app/rule.ts", "order for a week");
    write("semantics/sales.view.yml", "sql: sum(units)");
    git("add", ".");
    git("commit", "-qm", "the first rule");
    versions = {
      before: { name: "main", commit: git("rev-parse", "HEAD") },
      after: { name: "what is in this folder", commit: null }
    };
    write("app/rule.ts", "order for a month");
    write("semantics/sales.view.yml", "sql: sum(units) - sum(returned)");
    // Git does not know these yet, and a test changes nothing a person sees.
    write("app/page.tsx", "new");
    write("app/page.test.tsx", "a test");
    write("other-app/page.tsx", "new");
    write("app-2/page.tsx", "new");
    same = (await comparedWith(ORDERS, ORDERS)).walk;
  });

  it("says that the data may have no case for a change, when no number moved", async () => {
    const [note] = notesOn(join(root, "app"), versions, toldOf(), same);
    expect(note).toBe(
      "app/rule.ts, app/page.tsx changed and no number did: if one was meant to, this made-up data has no case for it (which row comes first, places and colours are not compared)"
    );
    const model =
      "the data model changed too, in sales.view.yml: what a view's own SQL does now is not seen here, run `oxyc model check`";
    const { walk } = await comparedWith(ORDERS, FEWER);
    expect(notesOn(join(root, "app"), versions, toldOf(), walk)).toEqual([model]);
    // One that is gone is not what it was either.
    const [plan] = same.screens as [ScreenWalk];
    const gone = { kind: "words", way: undefined, before: "$1,700.81", after: "" } as Found;
    const without = { ...same, screens: [{ ...plan, found: [gone] }] };
    expect(notesOn(join(root, "app"), versions, toldOf(), without)).toEqual([model]);
  });

  it("blames no made-up data where something was not opened, whatever path and name the change has", () => {
    symlinkSync(root, `${root}-link`);
    write("app/crème.ts", "new");
    const screens = same.screens.map((screen) => ({ ...screen, folded: 2 }));
    const [note] = notesOn(join(`${root}-link`, "app"), versions, toldOf(), { ...same, screens });
    expect(note).toMatch(/^app.rule.ts, app.crème.ts, .* was meant to, see what was not opened/);
    // A period and a tab may move a number only together.
    const mixed = same.screens.map((screen) => ({ ...screen, isMixed: true }));
    const notes = notesOn(join(root, "app"), versions, toldOf(), { ...same, screens: mixed });
    expect(notes[0]).toMatch(/ was meant to, see what was not opened/);
    expect(notes.at(-1)).toBe(
      "not opened: what two tabs or lists show together on Order plan, Stock"
    );
  });

  it("says what only one version asks, and which functions each ran for itself", () => {
    const sql = { kind: "sql", name: "sql", body: { sql: 'SELECT 1 FROM "prices"' } };
    const topic = { kind: "semantic", name: "query", body: { topic: "items" } };
    const calls = [ask("open-orders"), sql, topic] as DataCall[];
    const askedByOne = (): Both<DataCall[]> => [[], calls];
    const asked = (): Both<DataCall[]> => [[ask("order-rule")], [ask("order-rule"), ...calls]];
    const otherCode = ["order-rule", "open-orders", "send-mail"];
    expect(besides(toldOf({ answers: { asked, askedByOne }, otherCode }))).toEqual([
      "only the new version asks this of SQL on prices, items, the function open-orders: a number made from it has nothing to be compared with",
      "each version ran its own order-rule, on the same data: that code changed",
      "no screen asked for send-mail: that code changed and was not run"
    ]);
  });

  it("says what got no answer, in both versions or in one, and why", () => {
    const refused = (name: string, error: string, ...by: [boolean, boolean]) => ({
      call: ask(name),
      answer: refusal(409, error),
      by
    });
    const inVain = () => [
      refused("order-rule", "no such column", false, true),
      refused("till-lines", "there is no till here", true, true),
      refused("bank-lines", "there is no bank here", true, true),
      refused("bank-lines", "there is no bank here", true, true)
    ];
    expect(besides(toldOf({ answers: { inVain } }))).toEqual([
      "both versions got no answer from the function bank-lines, the function till-lines, so what shows it is not compared (till-lines answered 409: there is no till here)"
    ]);
    // What the change itself may have broken is said before all else.
    expect(aboveAll(toldOf({ answers: { inVain } }), same)).toEqual([
      "only the new version got no answer from the function order-rule (order-rule answered 409: no such column)"
    ]);
  });

  it("says first what makes the rest say little: screens, functions and sources that are not there", async () => {
    const { walk } = await comparedWith(ORDERS, FEWER);
    const asked = (): Both<DataCall[]> => [[ask("order-rule")], []];
    const told = toldOf({
      answers: { asked },
      gaps: () => ["its functions do not run: no esbuild"]
    });
    const [plan] = walk.screens as [ScreenWalk];
    const stops: Both<string[]> = [["no till"], ["no till", "no item 7"]];
    const screens = [{ ...plan, stops }];
    expect(aboveAll(told, { ...walk, screens })).toEqual([
      "1 screen of the new version does not open well: Order plan",
      "its functions do not run: no esbuild",
      "the two versions ask different sources (only the old one asks the function order-rule): what follows compares made-up rows with other made-up rows"
    ]);
    // Where no number moved there is nothing to doubt.
    expect(aboveAll(toldOf({ answers: { asked } }), same)).toEqual([]);
  });

  it("says how much was not opened, and what a new screen stops with", () => {
    const kinds = { "items/…": 12, "invoices/…": 1220, "notes/…": 2, "tags/…": 2, "tills/…": 1 };
    const leftOut = Object.entries(kinds).map(([like, count]) => ({ like, count }));
    const [plan] = same.screens as [ScreenWalk];
    const screens = [plan, { ...plan, label: "Notes", unseen: 1, folded: 45 }];
    const picture = { url: "data:image/webp;base64,", width: 1440, height: 900 };
    const alone = [{ label: "Suppliers", version: 1 as const, picture, stops: ["no supplier 7"] }];
    expect(besides(toldOf(), { leftOut, alone, screens })).toEqual([
      "Suppliers stops with: no supplier 7",
      "not opened: 1,237 more screens like invoices/…, items/…, notes/…, tags/… +1; 1 view of Notes; 45 parts behind a fold, a menu, a row, a list or a next page of Notes"
    ]);
  });

  it("names some of what could not be made up", () => {
    const gaps = () => ["no stock", "no prices", "no dates"];
    expect(besides(toldOf({ gaps }))).toEqual([
      "made-up data: no stock, no prices +1, `oxyc demo` lists them"
    ]);
  });
});
