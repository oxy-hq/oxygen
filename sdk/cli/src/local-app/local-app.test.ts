import { mkdirSync, realpathSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { beforeAll, describe, expect, it, onTestFinished, vi } from "vitest";
import { copyOfShop, shopAnswers } from "../testing/corner-shop.js";
import { type Answer, type AnswerSource, firstOf, frameAnswers, type Rows } from "./answers.js";
import { type LocalApp, localApp, workspaceNear } from "./app.js";
import { buildEnv, buildHere } from "./build.js";
import { callAt, type DataCall } from "./calls.js";
import { questionOf } from "./question.js";
import { serveApp } from "./serve.js";

process.env.OXYC_QUIET = "1";

const PROJECT = "/api/projects/00000000-0000-4000-8000-000000000003";
const OLDER = PROJECT.replace("projects/", "");
let app: LocalApp;

beforeAll(() => {
  app = buildHere(copyOfShop());
});

describe("the app a command is run in", () => {
  it("knows its address and the workspace it reads from, two folders up", () => {
    expect(app.basePath).toBe("/customer-apps/corner-shop/order-plan/");
    expect(app.workspace).toBe(realpathSync(dirname(dirname(app.dir))));
    expect(() => localApp(dirname(app.dir))).toThrow(/no oxy-app\.json/);
  });

  it("finds a workspace that is beside the folder of apps", () => {
    const root = dirname(dirname(copyOfShop()));
    const lone = join(root, "elsewhere", "apps", "one");
    mkdirSync(lone, { recursive: true });
    mkdirSync(join(root, "elsewhere", "oxy", "semantics"), { recursive: true });
    writeFileSync(join(root, "elsewhere", "oxy", "config.yml"), "models: []\n");
    expect(workspaceNear(lone, root)).toBe(realpathSync(join(root, "elsewhere", "oxy")));
    // Outside a repository the folder beside may be another project's.
    expect(workspaceNear(lone)).not.toBe(realpathSync(join(root, "elsewhere", "oxy")));
  });

  it("builds without the tokens of the person who runs it", () => {
    const secret = { OXY_TOKEN: "t", GH_TOKEN: "t" };
    const env = buildEnv(app, { PATH: "/bin", npm_config_token: "r", ...secret });
    expect(env).toMatchObject({ PATH: "/bin", npm_config_token: "r" });
    expect(env.OXY_TOKEN ?? env.GH_TOKEN).toBeUndefined();
    expect(env.OXY_APP_BASE_PATH).toBe(app.basePath);
  });
});

it.each([
  [`${PROJECT}/semantic-query`, "semantic"],
  [`${PROJECT}/query`, "sql"],
  [`${OLDER}/sql/query`, "sql"],
  [`${OLDER}/semantic`, "semantic"],
  ["/customer-apps/corner-shop/order-plan/fn/save-note", "function"],
  [`${PROJECT}/shell-context`, "frame"],
  ["/api/customer-apps/x/events", "beacon"],
  ["/api/work", "other"],
  ["/customer-apps/corner-shop/order-plan/notes", undefined]
])("a call to %s is %s", (path, kind) => {
  expect(callAt(path, "/customer-apps/corner-shop/order-plan/")?.kind).toBe(kind);
});

describe("a served build", () => {
  const serve = async (answer: AnswerSource, served = app) => {
    const { origin, log, close } = await serveApp(served, { answer });
    onTestFinished(close);
    const post = (path: string, body: unknown): Promise<Response> =>
      fetch(origin + path, { method: "POST", body: JSON.stringify(body) });
    return { root: origin + app.basePath, log, post };
  };
  const nothing: AnswerSource = async () => undefined;

  it("is a page at every address of the app, and no page for a file that is not there", async () => {
    const { root } = await serve(nothing);
    const page = await (await fetch(`${root}notes`)).text();
    expect(page.indexOf("window.__OXY_APP__")).toBeLessThan(page.indexOf("main.js"));
    expect(page).toContain('"basePath":"/customer-apps/corner-shop/order-plan/"');
    expect((await fetch(`${root}gone.js`)).status).toBe(404);
    expect((await fetch(`${root}..%2foxy-app.json`)).status).toBe(404);
  });

  it("has no hint that makes a browser reach another host", async () => {
    const built = copyOfShop();
    const hints = "<link rel='preconnect' href='//a.test'><link href=//b.test rel=dns-prefetch>";
    writeFileSync(join(built, "index.html"), `<head>${hints}<link href=a.css></head>`);
    const { root } = await serve(nothing, { ...app, built });
    expect(await (await fetch(root)).text()).toContain("</script><link href=a.css></head>");
  });

  it("lets a browser keep what has a sum of itself for a name, and nothing else", async () => {
    const built = copyOfShop();
    mkdirSync(join(built, "assets"));
    const files = ["assets/index-Ab12Cd34.js", "assets/dashboard.js", "index-Ab12Cd34.js"];
    for (const file of [...files, "index.html"]) writeFileSync(join(built, file), "1");
    const { root } = await serve(nothing, { ...app, built });
    const keptFor = async (path: string) => (await fetch(root + path)).headers.get("cache-control");
    expect(await Promise.all(["", ...files].map(keptFor))).toEqual([
      null,
      "public, max-age=31536000, immutable",
      null,
      null
    ]);
  });

  it("gives another site in the same browser nothing", async () => {
    const { root } = await serve(nothing);
    const asked = async (origin: string) => (await fetch(root, { headers: { origin } })).status;
    expect(await asked("https://elsewhere.example")).toBe(403);
    expect(await asked(new URL(root).origin)).toBe(200);
  });

  it("keeps a value from ending the script it is in", async () => {
    const { root } = await serve(nothing, { ...app, slug: "</script><script>alert(1)" });
    expect(await (await fetch(root)).text()).not.toContain("<script>alert(1)");
  });

  it("gives rows as the platform does, and with the header first at the older address", async () => {
    const { post } = await serve(shopAnswers);
    const question = { dimensions: ["suppliers.supplier_id"] };
    const now = (await (await post(`${PROJECT}/semantic-query`, question)).json()) as Rows;
    expect(now.rows[0]).toEqual(["S-1", "Blue Heron Trading", 20]);
    const older = (await (await post(`${OLDER}/semantic`, question)).json()) as unknown[][];
    expect(older.slice(0, 2)).toEqual([now.columns, ["S-1", "Blue Heron Trading", "20"]]);
  });

  it("streams what a function returned, its status, and what it threw", async () => {
    const answers: Record<string, Answer> = {
      ok: { status: 409, json: { message: "taken" } },
      bad: { status: 500, thrown: "x" }
    };
    const { post } = await serve(async ({ name }) => answers[name]);
    const said = async (name: string) => (await post(`${app.basePath}fn/${name}`, {})).text();
    expect(await said("ok")).toBe(
      'event: data\ndata: {"message":"taken"}\n\nevent: done\ndata: {"status":409}\n\n'
    );
    expect(await said("bad")).toBe(
      'event: error\ndata: {"error":"FunctionError","message":"x"}\n\n'
    );
  });

  it("refuses what nobody answers, and tells of an answer that broke as the platform does", async () => {
    const { post, log } = await serve(
      firstOf(frameAnswers(app), async ({ kind }) => {
        if (kind === "semantic") throw new Error("no such view");
        return undefined;
      })
    );
    expect((await post("/api/work", {})).status).toBe(404);
    const broken = await post(`${PROJECT}/semantic-query`, {});
    expect(await broken.json()).toEqual({ error: "no such view", message: "no such view" });
    expect(log.map(({ kind, status }) => [kind, status])).toEqual([
      ["other", 404],
      ["semantic", 500]
    ]);
  });
});

it("a call that closing cut off is told to nobody", async () => {
  const hear = vi.fn();
  let finish: ((answer: Answer) => void) | undefined;
  const answer: AnswerSource = () =>
    new Promise((answered) => {
      finish = answered;
    });
  const { origin, close } = await serveApp(app, { answer, hear });
  const asked = fetch(`${origin}/api/work`).catch(() => "cut off");
  await vi.waitUntil(() => finish);
  await close();
  finish?.({ status: 500 });
  expect(await asked).toBe("cut off");
  expect(hear).not.toHaveBeenCalled();
});

it("is the same question whatever the order of its parts", () => {
  const call: DataCall = {
    kind: "semantic",
    name: "semantic-query",
    method: "POST",
    path: "",
    query: "",
    body: { topic: "stock", dimensions: ["suppliers.supplier_id"] }
  };
  const other = { ...call, body: { dimensions: ["suppliers.supplier_id"], topic: "stock" } };
  expect(questionOf(other)).toBe(questionOf(call));
  expect(questionOf({ ...call, body: { topic: "sales" } })).not.toBe(questionOf(call));
});
