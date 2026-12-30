/**
 * The functions of a made-up app, bundled by the real esbuild and run on the
 * real Postgres in memory.
 */

import { existsSync } from "node:fs";
import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";
import type { DataCall } from "../local-app/calls.js";
import { BUSY_MACHINE, esbuild, handler, ownApp, plainWorld } from "../testing/own-app.js";
import { type FunctionRun, type OwnFunctions, ownFunctions } from "./own-functions.js";
import type { Command } from "./own-functions-bundle.js";
import { endsRun, endsTheOnlyRun } from "./own-functions-run.js";
import type { World } from "./world.js";

vi.setConfig(BUSY_MACHINE);

/** Where esbuild wrote them. */
let folder = "";

/** The same, and where it wrote. */
const bundler: Command = (pnpm, args, app) => {
  folder = args.find((word) => word.startsWith("--outdir="))?.slice(9) ?? "";
  return esbuild(pnpm, args, app);
};

const FUNCTIONS = {
  "save-note": handler(`
    const { text, stars } = JSON.parse(req.body);
    await ctx.oltp.exec("INSERT INTO notes (text, stars) VALUES ($1, $2::text::numeric)", [
      text, String(stars)
    ]);
    return Response.json({ saved: true });`),
  "save-badly": handler(`
    await ctx.oltp.tx(async (tx: any) => {
      await tx.exec("INSERT INTO notes (text) VALUES ($1)", ["half of it"]);
      await tx.exec("INSERT INTO notes (text, stars) VALUES ($1, $2)", ["lost", 4.5]);
    });`),
  "list-notes": handler(`
    return Response.json(await ctx.oltp.query("SELECT text FROM notes WHERE id > 6 ORDER BY id"));`),
  "tell-team": handler(`
    await ctx.email.send({ to: "sam@example.com", subject: "Order placed", html: "<p>hi</p>" });
    try {
      await ctx.fetch("https://api.example.com/orders?key=1", { method: "POST" });
    } catch (cause) {
      ctx.log("no luck:", cause.message);
    }
    return Response.json({ told: true });`),
  "read-data": handler(`
    const asked = await ctx.semantic.query({ dimensions: ["items.item"] });
    const { rows } = await ctx.query("SELECT 1 AS one");
    const batches: unknown[] = [];
    for await (const batch of ctx.queryStream("SELECT 3", { batchSize: 2 })) batches.push(batch);
    const failed = await ctx.query("FROM nowhere").catch((cause: Error) => cause.message);
    await ctx.airhouse.query("SELECT 2");
    return Response.json({ asked: asked.rows, rows, batches, failed });`),
  "add-shelf": handler(`
    await ctx.oltp.exec("INSERT INTO shelves VALUES ($1)", [JSON.parse(req.body).name]);`),
  "add-row": handler(`
    await ctx.airhouse.append("counts", [{ shelf: "Dairy", trays: 4 }]);
    await ctx.airhouse.exec("DELETE FROM app_shop_notes.counts WHERE trays = 0");`),
  "add-any": handler(`
    const { table = "counts", rows } = JSON.parse(req.body);
    await ctx.airhouse.append(table, rows);`),
  "keep-file": handler(`return Response.json(await ctx.storage.put("a.txt", "kept"));`),
  "look-around": handler(`
    const { places } = await ctx.org.places();
    const { assignments } = await ctx.org.assignments();
    const { body } = await ctx.storage.get(JSON.parse(req.body).key);
    const { SHOP_API_URL, SHOP_API_KEY } = ctx.env;
    return Response.json([
      places[0].name, assignments[0].role_name, body, SHOP_API_URL, SHOP_API_KEY
    ]);`),
  "no-power": handler(`
    try {
      await ctx.email.send({ to: "sam@example.com", subject: "Hi", html: "hi" });
    } catch (cause) {
      return Response.json({ message: "Not sent." }, { status: 500 });
    }`),
  breaks: handler(`
    const note = (req as any).note;
    return Response.json(note.text);`),
  slow: handler("await new Promise(() => undefined);"),
  "holds-on": handler(`
    await ctx.oltp.tx(async (tx: any) => {
      for (;;) await tx.query("SELECT text FROM notes ORDER BY id");
    });`),
  forgets: handler(`
    Promise.reject(new Error("nobody waited"));
    await new Promise(() => undefined);`),
  "writes-behind": handler(`
    void ctx.oltp.exec("INSERT INTO notes (text) VALUES ('behind its back')");
    void ctx.oltp.exec("INSERT INTO audit VALUES (1)");
    return Response.json({ saved: true });`),
  "breaks-behind": handler(`
    void (async () => (req as any).note.text)();
    return Response.json({ saved: true });`),
  "tells-kitchen": handler(`
    void ctx.fetch("https://kitchen.example/new", { method: "POST" });
    await ctx.oltp.query("SELECT 1 AS one");
    return Response.json({ saved: true });`),
  afresh: `let calls = 0;\n${handler(`
    const world = globalThis as any;
    world.seen = (world.seen ?? 0) + 1;
    const names = ["fetch", "process", "Buffer", "setTimeout", "Response"];
    const there = names.filter((name) => name in globalThis);
    return Response.json({ calls: (calls += 1), seen: world.seen, there }, { status: 201 });`)}`,
  nightly: handler("return Response.json(1);")
};

const OWN = { oltp: { enabled: true } };
const BRIEF = { ...OWN, timeoutSeconds: 1 };

const app = ownApp({
  migrations: {
    "0001_notes.sql":
      "CREATE TABLE notes (id int GENERATED ALWAYS AS IDENTITY, text text NOT NULL, stars numeric);" +
      "CREATE TABLE shelves (name text PRIMARY KEY)"
  },
  functions: FUNCTIONS,
  secrets: ["SHOP_API_URL", "SHOP_API_KEY"],
  declared: {
    "save-note": OWN,
    "save-badly": OWN,
    "list-notes": OWN,
    "tell-team": { email: { send: true } },
    "add-shelf": OWN,
    "writes-behind": OWN,
    "tells-kitchen": OWN,
    "add-row": { airhouse: { enabled: true } },
    "add-any": { airhouse: { enabled: true } },
    "read-data": { airhouse: { enabled: true } },
    "keep-file": { storage: { write: true } },
    "look-around": { org: { read: true }, storage: { read: true } },
    slow: BRIEF,
    "holds-on": BRIEF,
    nightly: { route: false, schedule: "0 9 * * *" }
  }
});

/** `SELECT 5` has the rows 1 to 5, and nothing else has an answer. */
const sql = vi.fn<World["sql"]>(async (asked) => {
  const count = Number(/^SELECT (\d+)/.exec(asked.sql)?.[1]);
  if (!count) throw new Error("no such table");
  return { columns: ["one"], rows: Array.from({ length: count }, (_, i) => [i + 1]) };
});

let own: OwnFunctions;
const runs: FunctionRun[] = [];
const add = vi.fn();

beforeAll(async () => {
  // As `main.ts` does.
  process.on("unhandledRejection", endsRun);
  own = await ownFunctions(app, plainWorld({ sql, add }), bundler);
  own.onRun((run) => runs.push(run));
});

afterAll(() => own.close());

const calling = (name: string, body: unknown): DataCall => ({
  kind: "function",
  name,
  method: "POST",
  path: `${app.basePath}fn/${name}`,
  query: "",
  body
});

/** Call a function: what the page gets, and what is known of the run. */
async function call(name: string, body: unknown = {}) {
  const before = runs.length;
  const answer = await own.answer(calling(name, body));
  return { answer, run: runs[before] };
}

describe("an app's own functions", () => {
  it("list what another one saved, and nothing of what one saved by half", async () => {
    const saved = await call("save-note", { text: "count the trays", stars: 4.5 });
    expect(saved.answer).toEqual({ status: 200, json: { saved: true } });
    const { answer, run } = await call("save-badly");
    expect(answer?.thrown).toMatch(
      /^function threw: HostError: ctx\.tx: cannot bind a number to parameter \$2, which Postgres inferred as `numeric`.*\n {4}at functions\/save-badly\.ts:\d+/
    );
    expect(run?.refused).toEqual([expect.stringContaining("cannot bind a number")]);
    expect((await call("list-notes")).answer?.json).toEqual([{ text: "count the trays" }]);
  });

  it("send nothing out of this machine, and it is told what they would have sent", async () => {
    const { answer, run } = await call("tell-team");
    expect(answer).toEqual({ status: 200, json: { told: true } });
    expect(run).toMatchObject({
      wouldHave: [expect.stringMatching(/^called ctx\.email\.send \(.*"sam@example\.com".*\)$/)],
      outside: ["api.example.com"],
      refused: [],
      logs: [expect.stringContaining("was not called, because nothing leaves this machine")]
    });
  });

  it("are refused a second row of one name, and it is known whether the first was made up", async () => {
    for (const [at, name] of ["name 1", "Dairy", "Dairy"].entries()) {
      const { run } = await call("add-shelf", { name });
      expect([run?.refused.length, run?.wasSavedBefore]).toEqual([at === 1 ? 0 : 1, at === 2]);
    }
  });

  it("add rows to the made-up data, and it is told what else they would have changed", async () => {
    const { run } = await call("add-row");
    expect(add).toHaveBeenCalledWith("app_shop_notes.counts", [{ shelf: "Dairy", trays: 4 }]);
    expect(run?.wouldHave).toEqual([expect.stringContaining("called ctx.airhouse.exec")]);
  });

  it.each([
    [{ rows: [] }, "ctx.airhouse: `rows` must be a non-empty array"],
    [{ rows: ["Dairy"] }, "each row must be an object"],
    [{ rows: [{ shelf: "Dairy", trays: 4 }, { shelf: "Tins" }] }, "row missing column 'trays'"],
    [{ rows: [{ shelf: "🥚".slice(0, 1) }] }, "cut in the middle of a character"],
    [{ table: "Counts", rows: [{ trays: 4 }] }, "`table` must be a bare lowercase table name"],
    [{ table: "app_shop_notes.counts", rows: [{ trays: 4 }] }, 'pass no schema (got "app_shop']
  ])("are refused to add what the platform does not take: %j", async (sent, why) => {
    add.mockClear();
    const { run } = await call("add-any", sent);
    expect(run?.refused).toEqual([expect.stringContaining(why)]);
    expect(add).not.toHaveBeenCalled();
  });

  it("leave no folder behind, whenever the person ends the command", () => {
    expect([folder.includes("oxyc-functions-"), existsSync(folder)]).toEqual([true, false]);
  });

  it("read the made-up data by each of its ways", async () => {
    expect((await call("read-data")).answer?.json).toEqual({
      asked: [{ items__item: "tray" }],
      rows: [{ one: 1 }],
      batches: [[{ one: 1 }, { one: 2 }], [{ one: 3 }]],
      failed: expect.stringMatching(/ctx\.query.*no such table/)
    });
    // Airhouse is not the workspace's own database, which can be of another kind.
    expect(sql).toHaveBeenLastCalledWith({ sql: "SELECT 2", database: "airhouse" });
  });

  it("find the stores and who is in charge, a file another one kept, and their secrets", async () => {
    const { answer: kept } = await call("keep-file");
    expect((await call("look-around", kept?.json)).answer?.json).toEqual([
      "location_name 1",
      "Store manager",
      "kept",
      "https://shop-api-url.example.com",
      "made-up"
    ]);
  });

  it("are refused what the manifest does not declare, also when they hide it", async () => {
    const { answer, run } = await call("no-power");
    expect(answer).toEqual({ status: 500, json: { message: "Not sent." } });
    expect(run?.refused).toEqual([expect.stringContaining("EmailCapabilityMissing")]);
    expect(run?.wouldHave).toEqual([]);
  });

  it.each([
    [
      "breaks",
      "function threw: TypeError: Cannot read properties of undefined (reading 'text')\n" +
        "    at functions/breaks.ts:4"
    ],
    ["forgets", expect.stringMatching(/^function threw: Error: nobody waited/)],
    ["slow", "function execution timed out"],
    // It asks its own tables again and again, and must not keep them from the next call.
    ["holds-on", "function execution timed out"]
  ])("that give no answer say so as the platform does: %s", async (name, thrown) => {
    expect((await call(name)).answer).toEqual({ status: 500, thrown });
    expect((await call("list-notes")).answer?.status).toBe(200);
  });

  it.each([
    ["writes-behind", /^function threw: HostError: ctx\.oltp: exec: query failed: \[42P01\]/],
    ["breaks-behind", /^function threw: TypeError: .*\n {4}at functions\/breaks-behind\.ts:3/]
  ])("keep an answer that came before a forgotten promise failed: %s", async (name, why) => {
    // Another one has the tables at that moment.
    const other = own.answer(calling("list-notes", {}));
    const answer = await own.answer(calling(name, {}));
    expect(answer).toEqual({ status: 200, json: { saved: true } });
    expect(runs.find((run) => run.call.name === name)?.thrown).toMatch(why);
    await other;
  });

  it("carry out what they forgot, and lose nothing by a call that fails only here", async () => {
    expect((await call("list-notes")).answer?.json).toContainEqual({ text: "behind its back" });
    const { answer, run } = await call("tells-kitchen");
    expect(answer?.json).toEqual({ saved: true });
    expect([run?.thrown, run?.outside]).toEqual([undefined, ["kitchen.example"]]);
  });

  it.each([
    ["one of the host's", Object.assign(new Error("gone"), { name: "HostError" }), true],
    ["one of its own code", Object.assign(new Error("gone"), { stack: "at oxy:function:3" }), true],
    ["no error at all", "gone", true],
    ["one of this program's", new Error("gone"), false]
  ])(
    "end by a forgotten promise that names no run, unless it is not theirs: %s",
    async (_, cause, isTheirs) => {
      let said: boolean | undefined;
      sql.mockImplementationOnce(async () => {
        said = endsTheOnlyRun(cause);
        return { columns: ["one"], rows: [[1]] };
      });
      const { answer } = await call("read-data");
      expect(said).toBe(isTheirs);
      expect(answer?.status).toBe(isTheirs ? 500 : 200);
    }
  );

  it("start afresh at every call, in a world with what the platform puts there", async () => {
    await call("afresh");
    expect((await call("afresh")).answer).toEqual({
      status: 201,
      json: { calls: 1, seen: 1, there: ["Response"] }
    });
  });

  it.each([
    ["nightly", "is not served over HTTP"],
    ["nothing", "no function named 'nothing' in the live build"]
  ])("that no page may call answer so, as does a name nobody has: %s", async (name, why) => {
    const { answer } = await call(name);
    expect(answer).toMatchObject({ status: 404, json: { message: expect.stringContaining(why) } });
  });
});

it("closing ends what still runs, and does not wait for its time to be up", async () => {
  const some = await ownFunctions(app, plainWorld(), bundler);
  const waiting = ["slow", "holds-on"].map((name) => some.answer(calling(name, {})));
  await some.close();
  const cancelled = { status: 500, thrown: "function was cancelled" };
  expect(await Promise.all(waiting)).toEqual([cancelled, cancelled]);
});

it("where one does not bundle none runs, as after a publish, and the tables are filled", async () => {
  const functions = {
    good: handler("return Response.json(1);"),
    bad: `import { gone } from "./not-there";\n${handler("return gone;")}`
  };
  const migrations = { "0001_notes.sql": "CREATE TABLE notes (text text)" };
  const why = 'Could not resolve "./not-there" (functions/bad.ts:1)';
  const some = await ownFunctions(ownApp({ functions, migrations }), plainWorld(), bundler);
  try {
    expect(some.gaps()).toEqual([`its functions do not run: ${why} (publish needs it too)`]);
    expect(some.tables).toEqual([{ name: "notes", rows: 6 }]);
    expect(await some.answer(calling("good", {}))).toMatchObject({
      status: 500,
      json: { message: `good does not bundle: ${why}` }
    });
  } finally {
    await some.close();
  }
});
