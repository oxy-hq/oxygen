import { describe, expect, it } from "vitest";
import { type Answer, refusal } from "../local-app/answers.js";
import type { LocalApp } from "../local-app/app.js";
import type { DataCall } from "../local-app/calls.js";
import { type SampleSource, tellBoth } from "./told.js";

const appOf = (dir: string, names: string[]) =>
  ({
    dir,
    workspace: `${dir}-model`,
    manifest: { functions: Object.fromEntries(names.map((name) => [name, {}])) }
  }) as unknown as LocalApp;

const OLD = appOf("/old", ["plan", "notes", "prices"]);
const NEW = appOf("/new", ["plan", "notes"]);

const ask = (kind: DataCall["kind"], name: string, body: unknown = {}) =>
  ({ kind, name, query: "", body }) as DataCall;

/** The code of each function: the two versions differ in `plan`, and only the old one has `prices`. */
const code = async (app: LocalApp) =>
  new Map([
    ["plan", `the rule in ${app.dir}`],
    ["notes", "the same"],
    ...(app === OLD ? [["prices", "gone"] as const] : [])
  ]);

/** Both versions told of `sample`, which says who answered, and with the code of which functions. */
async function told() {
  const open = new Set<number>();
  let opened = 0;
  const sample = (async ({ dir, workspace, manifest }: LocalApp) => {
    const id = opened++;
    open.add(id);
    const functions = manifest.functions as Record<string, { entry?: string }>;
    return {
      answer: async ({ name }: DataCall): Promise<Answer> => {
        if (name === "stuck") return refusal(500, "it is busy");
        return name === "old_prices" && workspace === NEW.workspace
          ? refusal(400, "no such topic")
          : { status: 200, json: [dir, workspace, functions[name]?.entry] };
      },
      gaps: () => Object.keys(functions).map((name) => `its function ${name} does not bundle`),
      close: async () => void open.delete(id)
    };
  }) as unknown as SampleSource;
  const both = await tellBoth([OLD, NEW], sample, Date.UTC(2026, 11, 8, 18), code);
  const [old, now] = both.answers.sources;
  const saidBy = (source: typeof old) => async (call: DataCall) =>
    (await source(call)) as { status: number; json: unknown };
  return { ...both, open, toOld: saidBy(old), toNew: saidBy(now) };
}

describe("what two versions of an app are told", () => {
  it("tells both the same where the code is the same, whatever the clock says", async () => {
    const { toOld, toNew } = await told();
    const at = (since: string) => ask("semantic", "items", { since });
    const first = await toNew(at("2026-12-08T18:00:01.120Z"));
    expect(await toOld(at("2026-12-08T18:00:03.007Z"))).toBe(first);
    expect(await toOld(at("2026-12-09T18:00:03.007Z"))).not.toBe(first);
    expect(await toOld(ask("function", "notes"))).toBe(await toNew(ask("function", "notes")));
  });

  it("runs a function as each version has it, on the new version's data", async () => {
    const { toOld, toNew, otherCode, gaps, close, open } = await told();
    const plan = ask("function", "plan");
    expect((await toOld(plan)).json).toEqual(["/new", "/new-model", "/old/functions/plan.ts"]);
    expect((await toNew(plan)).json).toEqual(["/new", "/new-model", "/new/functions/plan.ts"]);
    const gone = await toOld(ask("function", "prices"));
    expect(gone.json).toEqual(["/new", "/new-model", "/old/functions/prices.ts"]);
    expect(otherCode).toEqual(["plan"]);
    // Each is there twice for the made-up rows, and once for a person.
    expect(gaps()).toEqual([
      "its function plan does not bundle",
      "its function notes does not bundle"
    ]);
    await close();
    expect(open.size).toBe(0);
  });

  it("tells the old version of what only its own data model has", async () => {
    const { toOld, toNew, answers } = await told();
    const prices = ask("semantic", "old_prices");
    expect((await toOld(prices)).json).toEqual(["/old", "/old-model", undefined]);
    expect((await toNew(prices)).status).toBe(400);
    expect(answers.inVain()).toMatchObject([{ call: prices, by: [false, true] }]);
    // One that merely fails is not asked of the old data instead.
    const stuck = ask("semantic", "stuck");
    expect(await toOld(stuck)).toBe(await toNew(stuck));
    expect(answers.inVain()[1]).toMatchObject({ call: stuck, by: [true, true] });
  });

  it("knows what only one version asked, but for one more part of a list", async () => {
    const { toOld, toNew, answers } = await told();
    await toOld(ask("function", "stock", { from: 0 }));
    for (const from of [0, 100]) await toNew(ask("function", "stock", { from }));
    await toNew(ask("semantic", "suppliers"));
    expect(answers.askedByOne()).toEqual([[], [ask("semantic", "suppliers")]]);
  });
});
