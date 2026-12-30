import { runInThisContext } from "node:vm";
import { describe, expect, it } from "vitest";
import { filesFrom } from "../made-up.js";
import { Modules } from "./modules.js";
import { Resolver } from "./resolve.js";
import { HOLE, isUnknown, restOf, unknownsIn } from "./unknown.js";

function modulesOf(texts: Record<string, string>): Modules {
  const files = filesFrom(texts);
  return new Modules(files, new Resolver(files));
}

/** Every value that `answer` can have, by the ways that the open choices of the files can go. */
function waysOf(texts: Record<string, string>): { found: unknown[]; cut: boolean } {
  const modules = modulesOf(texts);
  const ways = modules.machine.everyWay(() => modules.value("app/main.tsx", "answer"));
  expect([...modules.unread]).toEqual([]);
  return ways;
}

const waysIn = (text: string): unknown[] => waysOf({ "app/main.tsx": text }).found;

/** The one value that `answer` has. */
function answerIn(text: string, others: Record<string, string> = {}): unknown {
  const { found } = waysOf({ "app/main.tsx": text, ...others });
  expect(found).toHaveLength(1);
  return found[0];
}

describe("what a source file comes to without being run by JavaScript", () => {
  it.each([
    `const a = { b: ["x", { c: 1 }] }; export const answer = \`\${a.b[0]}\${a.b[1].c + 1}\`.toUpperCase();`,
    'const a = { x: 1, y: 2 }, b = ["x"]; export const answer = [{ ...a, y: 3 }, ...b, JSON.parse(JSON.stringify({ c: b, d: undefined }))];',
    "const f = ({ a: [, b], ...c }, { d = 4 } = {}, ...e) => [b, c, d, e]; export const answer = f({ a: [1, 2], g: 3 });",
    "const g = 2; export const answer = f(3)(5); function f(a) { return (b) => a * b * g }",
    "const f = () => 1; f.fields = [2]; const o = { n: f(), up() { return this.n + 1 } }; export const answer = [o.up(), f.fields, typeof f];",
    'export const answer = ["b", "a"].map((x, i) => x + i).filter((x) => x !== "c").sort().toString();',
    "let sum = 0; for (const n of [1, 2, 3]) { if (n === 2) continue; sum += n } for (let i = 0; i < 3; i++) sum += i; export const answer = sum;",
    "const all = []; for (const k in { a: 1, b: 2 }) all.push(k); do all.pop(); while (all.length > 1); export const answer = all;",
    'const f = (k) => { switch (k) { case "a": return 1; case "b": return 2; default: return 3 } }; export const answer = [f("b"), f("z")];',
    "const f = async (a) => ({ a }); export const answer = (await Promise.all([f(1), f(2)])).length + (await f(3).then((b) => b.a));",
    'let a = ""; try { throw { why: "no" } } catch (e) { a = e.why } finally { a += "!" } export const answer = a;',
    'const a = { b: null }; export const answer = [a?.b?.c.d, a.x?.(), a.b ?? 1, "b" in a, String(a.x)];',
    'const m = new Map([["a", 1]]); m.set("b", 2); export const answer = [m.size, m.get("b"), [...new Set([1, 1])], Object.fromEntries([...m.keys()].map((k) => [k, 0]))];',
    'let n = 1; n = n + 1; n++; const a = ["x"]; if (true) a.push("y"); const o = { b: 1, c: 2 }; delete o.b; export const answer = [n, a, o];'
  ])("is what JavaScript makes of it: %s", async (text) => {
    const program = `(async () => { ${text.replace("export ", "")} return answer; })()`;
    expect(answerIn(text)).toEqual(await runInThisContext(program));
  });

  it("is not known where the language has more than is listed here", () => {
    const text =
      "export const answer = [~5, 2 ** 3, Array(3).fill(1), Object.hasOwn({ a: 1 }, 'a'), (() => 1).name, {}.toString(), new Map().values().next()];";
    expect((answerIn(text) as unknown[]).filter(isUnknown)).toHaveLength(7);
  });

  it("follows what a file gets from others", () => {
    const text = `
      import all, { units, type Row } from "./data/fields";
      import * as names from "@/names";
      import { shared } from "@shop/shared/fields";
      import rows from "./rows.json";
      export const answer = [all, units, names.cost, shared, rows[0].a];
    `;
    const others = {
      "app/package.json": '{ "name": "app" }',
      "app/data/fields/index.ts": 'export default 1;\nexport { u as units } from "../more";\n',
      "app/data/more.js": "export const u = 2;",
      "app/src/names.ts": 'export * from "./deep";',
      "app/src/deep.ts": "export const cost = 3;",
      "app/rows.json": '[{ "a": 5 }]',
      "shared/package.json": '{ "name": "@shop/shared" }',
      "shared/src/fields.ts": "export const shared = 4;"
    };
    expect(answerIn(text, others)).toEqual([1, 2, 3, 4, 5]);
  });

  it("does not run in a circle", () => {
    const text = 'import { b } from "./b"; export const a = 1; export const answer = b;';
    const other = 'import { a } from "./main"; export const b = [a]; export * from "./main";';
    expect(answerIn(text, { "app/b.ts": other })).toEqual([1]);
    expect(isUnknown(answerIn("const a = b; const b = a; export const answer = a;"))).toBe(true);
  });
});

describe("what the source does not tell", () => {
  it("goes both ways where it decides something, and stays decided on each", () => {
    const text = `
      const fields = ["a"];
      const flag = window.flag;
      if (flag) fields.push("b");
      export const answer = [...fields, flag ? "c" : "d", !flag ? "e" : "f"];
    `;
    // What one way changed is not changed for the other.
    expect(waysIn(text)).toEqual([
      ["a", "b", "c", "f"],
      ["a", "d", "e"]
    ]);
  });

  it("is one answer to one question, wherever it is asked", () => {
    const text = `
      const view = window.view;
      const fields = view === "day" ? ["day"] : view === "week" ? ["week"] : [];
      if (view !== "day") fields.push("total");
      export const answer = [...fields, view === "week" ? "by week" : ""].join();
    `;
    expect(new Set(waysIn(text))).toEqual(new Set(["day,", "total,", "week,total,by week"]));
  });

  it("is no choice where only a number or a yes hangs on it", () => {
    expect(isUnknown(answerIn("export const answer = window.many ? 10 : 20;"))).toBe(true);
  });

  it("leaves a hole in a text, an item in a list, and a word on an object that may hold more", () => {
    const text = `export const answer = [\`sales.\${window.name}\`, { a: Date.now() * 2, ...window.rest }, ...window.more, \`\${[window.name]}\`];`;
    const [name, object, more, list] = answerIn(text) as [unknown, object, unknown, unknown];
    expect(name).toMatchObject({ hints: { text: `sales.${HOLE}` } });
    expect(restOf(object)).toBeDefined();
    // What it may hold as well, and what was made of something unknown.
    expect(unknownsIn(object)).toHaveLength(2);
    expect([more, list].every(isUnknown)).toBe(true);
  });

  it("does not say that a list has no such item", () => {
    const isIn = (wanted: string) =>
      answerIn(`export const answer = [...window.all, "a"].includes("${wanted}");`);
    expect([isIn("a"), isUnknown(isIn("b"))]).toEqual([true, true]);
  });

  it("is what a screen keeps for itself, until it is asked how the screen opens", () => {
    const modules = modulesOf({
      "app/main.tsx":
        'import { useState } from "react"; export const answer = f(); function f() { const [a] = useState("week"); return a }'
    });
    const read = () => modules.machine.everyWay(() => modules.value("app/main.tsx", "answer"));
    expect(read().found.every(isUnknown)).toBe(true);
    modules.machine.state = "first";
    expect(read().found).toEqual(["week"]);
  });
});

describe("a program that leads nowhere", () => {
  it("is left where it throws", () => {
    const text =
      "export const answer = f(window.a); function f(a) { if (!a) throw a; return window.b ? 1 : a.x.y ? 2 : {}.c[a] }";
    expect(waysIn(text)).toEqual([1, 2]);
  });

  const choices = Array.from({ length: 12 }, (_, at) => `window.a${at} ? "x" : "y"`);

  it.each([
    ["does not end", "export const answer = f(); function f() { for (;;); }"],
    [
      "leaves a loop by its name",
      "export const answer = f(); function f() { a: for (;;) break a; }"
    ],
    ["calls itself for ever", "export const answer = f(1); function f(a) { return f(a + 1) }"],
    ["can go too many ways", `export const answer = [${choices.join()}];`]
  ])("is given up when it %s, and that is said", (_, text) => {
    expect(waysOf({ "app/main.tsx": text }).cut).toBe(true);
  });

  it("reaches nothing of the machine that reads it", () => {
    const text =
      'export const answer = [process, (() => 1).constructor, [].__lookupGetter__("__proto__"), [][["constructor"]], "a".constructor("b")];';
    expect((answerIn(text) as unknown[]).every(isUnknown)).toBe(true);
  });
});
