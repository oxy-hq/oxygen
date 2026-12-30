import { posix } from "node:path";
import { describe, expect, it } from "vitest";
import { filesFrom } from "../made-up.js";
import { Modules } from "../run/modules.js";
import { Resolver } from "../run/resolve.js";
import { appsIn } from "./apps.js";
import type { Question } from "./question.js";
import { type AppReading, readApp } from "./read-app.js";
import { inWords } from "./screens.js";

const HOOK = 'import { useSemanticQuery } from "@oxy-hq/sdk";\n';

/** What is read of an app that is made of these files, and lies in `folder`. */
function readingOf(texts: Record<string, string>, folder = "app/"): AppReading {
  const all = {
    "oxy-app.json": '{ "slug": "sales", "name": "Sales" }',
    "package.json": '{ "name": "sales" }',
    "index.html": '<script type="module" src="/src/main.tsx"></script>',
    ...texts
  };
  const files = filesFrom(
    Object.fromEntries(Object.entries(all).map(([path, text]) => [posix.join(folder, path), text]))
  );
  const resolver = new Resolver(files);
  const [app] = appsIn(files, resolver);
  if (!app) throw new Error("the made-up app was not found");
  return readApp(app, files, new Modules(files, resolver));
}

/** A question in one line: its topic, and what it names of it. */
const inShort = ({ topic, dimensions, measures, times, filters, sorted = [] }: Question) => {
  const named = [...dimensions, ...measures, ...times.map((each) => each.dimension)];
  const rest = [
    ...filters.map(({ field, op }) => `${field} ${op}`),
    ...sorted.map((by) => `by ${by}`)
  ];
  return `${topic}: ${[...named, ...rest].join(", ")}`;
};

/** Every place that asks, as `file:line`, with what it asks. */
const asksOf = (texts: Record<string, string>): Record<string, string[]> =>
  Object.fromEntries(
    readingOf(texts).asked.map(({ spot, questions, partly }) => [
      `${spot.path.slice(8)}:${spot.line}${partly ? ", in part" : ""}`,
      questions.map(inShort).sort()
    ])
  );

const asksIn = (text: string): Record<string, string[]> => asksOf({ "src/main.tsx": text });

describe("the questions of an app", () => {
  it("are found where a screen asks the platform's own hook", () => {
    const text = `${HOOK}
      const VIEW = "sales";
      export function Total() {
        const { rows } = useSemanticQuery({
          topic: "sales",
          measures: [\`\${VIEW}.units\`],
          time_dimensions: [{ dimension: "sales.day", granularity: "week" }],
          filters: [{ field: "sales.shop", op: "eq", value: useShop() }],
          orders: [{ field: "sales.day", direction: "desc" }]
        });
      }`;
    expect(asksIn(text)).toEqual({
      "main.tsx:5": ["sales: sales.units, sales.day, sales.shop eq, by sales.day"]
    });
  });

  it("are told of the place that decides, however the question is sent", () => {
    const text = `
      const base = window.__OXY_APP__.apiBaseUrl;
      const post = (path, body) => fetch(base + path, { method: "POST", body: JSON.stringify(body) });
      const client = { get: (question) => post(\`/api/projects/\${window.id}/semantic-query\`, { ...question, limit: 10 }) };
      client.get({ topic: "stock", dimensions: ["stock.item"] });
      window.rows.get({ topic: "no question", dimensions: ["to the.client"] });
      post("/api/other", { topic: "nothing", dimensions: ["nothing.x"] });
      fetch("https://example.com/semantic-query-docs");
    `;
    expect(asksIn(text)).toEqual({ "main.tsx:5": ["stock: stock.item"] });
  });

  it("are followed through hooks and files to the screen that decides", () => {
    const asks = asksOf({
      "src/main.tsx": `import { Orders } from "./Orders";
        import Shelf from "@/Stock";
        render(<><Orders /><Shelf /></>);`,
      "src/Orders.tsx": `import { useRows as useAll } from "./data";
        export const Orders = () => useAll("orders", ["orders.day"]);`,
      "src/Stock.tsx": `import * as data from "./data";
        export default function Stock({ fields = ["stock.item"] }) { return data.useRows("stock", fields); }`,
      "src/data.ts": `import { useMemo } from "react";
        ${HOOK}export function useRows(topic: string, dimensions: string[]) {
        const question = useMemo(() => ({ topic, dimensions }), [topic]);
        return useSemanticQuery(question);
      }`
    });
    // What the stock screen shows is decided where it is put on the page.
    expect(asks).toEqual({
      "Orders.tsx:2": ["orders: orders.day"],
      "main.tsx:3": ["stock: stock.item"]
    });
  });

  it("are found under every other name that a hook is given on the way", () => {
    const ask = (hook: string, field: string) =>
      `${hook}({ topic: "sales", measures: ["${field}"] })`;
    const asks = asksOf({
      "src/main.tsx": `import * as sdk from "@oxy-hq/sdk";
        import { useModel, useOld } from "./names";
        import useAnything from "./own";
        import { lazy, memo } from "react";
        const hooks = { rows: useOld };
        const Later = lazy(() => import("./Later"));
        ${ask("sdk.useSemanticQuery", "a.whole_package")};
        ${ask("useModel", "a.passed_on")};
        ${ask("hooks.rows", "a.kept_in_an_object")};
        ${ask("useAnything", "a.the_default")};
        <Later field="a.on_a_later_screen" />;`,
      "src/names.ts": `export { useSemanticQuery as useModel } from "@oxy-hq/sdk";
        import { useSemanticQuery } from "./own";
        /** The old name. */
        export const useOld: typeof useSemanticQuery = useSemanticQuery;`,
      "src/own.ts": `import { useSemanticQuery as useOfSdk } from "@oxy-hq/sdk";
        export function useSemanticQuery(question) { return useOfSdk({ ...question, limit: 5 }); }
        export default useSemanticQuery;`,
      "src/Later.tsx": `import { memo } from "react"; ${HOOK}
        function Table({ field }) { return ${ask("useSemanticQuery", "a.b").replace('"a.b"', "field")}; }
        export default memo(Table);`
    });
    expect(asks).toEqual({
      "main.tsx:7": ["sales: a.whole_package"],
      "main.tsx:8": ["sales: a.passed_on"],
      "main.tsx:9": ["sales: a.kept_in_an_object"],
      "main.tsx:10": ["sales: a.the_default"],
      "main.tsx:11": ["sales: a.on_a_later_screen"]
    });
  });

  it.each([
    ["an app", "app/"],
    ["an app at the top of its repository", ""]
  ])("are found in %s behind an alias that is called like one file", (_, folder) => {
    const aliases = ["@screens/waste.js", "~stock", "#/shelf", "@ui/table", "@charts/lines"];
    const found = ["screens/waste.tsx", "src/parts/stock/index.ts", "src/shelf.ts"];
    // A package is called like the first, and the last two are called the same.
    const others = ["src/charts/lines.ts", "src/old/ui/table.tsx", "src/ui/table.tsx"];
    const asking = (path: string): [string, string] => [
      path,
      `${HOOK} useSemanticQuery({ topic: "a", measures: ["${path}"] });`
    ];
    const texts = {
      "package.json": '{ "name": "sales", "dependencies": { "@charts/lines": "1.0.0" } }',
      "src/main.tsx": aliases.map((each) => `import "${each}";`).join("\n"),
      ...Object.fromEntries([...found, ...others].map(asking))
    };
    const { asked, unreached } = readingOf(texts, folder);
    expect(asked.map(({ spot }) => spot.path)).toEqual(found.map((path) => folder + path));
    expect(unreached).toEqual(others.map((path) => folder + path));
  });

  it("are not looked for behind the name of a package that only the top of the repository has", () => {
    const { asked, unreached } = readingOf({
      "../package.json": '{ "dependencies": { "@charts/lines": "1.0.0" } }',
      "src/main.tsx": 'import "@charts/lines";',
      "src/old/charts/lines.tsx": `${HOOK} useSemanticQuery({ topic: "a", measures: ["a.b"] });`
    });
    expect([asked, unreached]).toEqual([[], ["app/src/old/charts/lines.tsx"]]);
  });

  it("are all that can be asked where the screen decides later", () => {
    const text = `${HOOK}
      export function Report({ view }) {
        const [byDay, setByDay] = useState(false);
        const dimensions = byDay ? ["sales.day"] : [];
        if (view === "items") dimensions.push("sales.item");
        return useSemanticQuery({ topic: "sales", dimensions, measures: ["sales.units"] });
      }`;
    expect(asksIn(text)["main.tsx:7"]).toEqual([
      "sales: sales.day, sales.item, sales.units",
      "sales: sales.day, sales.units",
      "sales: sales.item, sales.units",
      "sales: sales.units"
    ]);
  });

  it("are those that hold each shop against its peers, too", () => {
    const text = `import { PeerCohortClient } from "@oxy-hq/sdk";
      const post = (path, options) => fetch(\`/api/projects\${path}\`, options);
      const load = (client, question) => (question ? client.resolve(question) : Promise.resolve([]));
      const about = (measure) => ({ entity: "shop", measure, time_dimension: "sales.day", period: [] });
      load(new PeerCohortClient(window.config, post), { ...about("sales.units"), cohort: "shop.same_size" });
      load(window.nobody, { measure: "to a client that.nobody_knows" });
      window.oxy.peerCohort.resolve(about("sales.returns"));
      fetch("/api/projects/1/semantic/cohort", { body: JSON.stringify(about(window.measure)) });
    `;
    expect(asksIn(text)).toEqual({
      "main.tsx:5": [": sales.units, sales.day in_date_range"],
      "main.tsx:7": [": sales.returns, sales.day in_date_range"],
      "main.tsx:8, in part": []
    });
    const [first] = readingOf({ "src/main.tsx": text }).asked;
    expect(first?.questions[0]?.peers).toEqual({ entity: "shop", group: "same_size" });
  });

  it("are one for each item of a list that is written down", () => {
    const text = `${HOOK}
      const CARDS = [{ id: "units", field: "sales.units" }, { id: "net", field: "sales.net" }];
      function Card({ field }) { return useSemanticQuery({ topic: "sales", measures: [field] }); }
      export const Cards = () => CARDS.map((card) => <Card key={card.id} field={card.field} />);`;
    expect(asksIn(text)).toEqual({ "main.tsx:5": ["sales: sales.net", "sales: sales.units"] });
  });

  it("are found in a function where the manifest says that it lies", () => {
    const { asked } = readingOf({
      "oxy-app.json": '{ "functions": { "weekly": { "entry": "functions/weekly/index.ts" } } }',
      "src/main.tsx": "",
      "functions/weekly/index.ts": 'ctx.semantic.query({ topic: "x", measures: ["x.y"] });'
    });
    expect(asked.map(({ spot }) => spot.screens)).toEqual([["function weekly"]]);
  });

  it("are not those of code that nobody uses, nor of tests", () => {
    const texts = {
      "src/main.tsx": `${HOOK}
        function useOld(topic) { return useSemanticQuery({ topic, measures: ["old.units"] }); }
        export const Now = () => useSemanticQuery({ topic: "sales", measures: ["sales.units"] });`,
      "src/Forgotten.tsx": `${HOOK} useSemanticQuery({ topic: "gone", measures: ["gone.x"] });`,
      "functions/mail.test.ts": 'ctx.semantic.query({ topic: "x", measures: ["x.y"] });',
      "dev/server.ts": 'ctx.semantic.query({ topic: "x", measures: ["x.y"] });'
    };
    expect(asksOf(texts)).toEqual({ "main.tsx:4": ["sales: sales.units"] });
    expect(readingOf(texts).unreached).toEqual(["app/src/Forgotten.tsx"]);
  });
});

describe("what cannot be read in an app", () => {
  it("is said of the place, with what is known of it", () => {
    const text = `${HOOK}
      export function Free({ picked }) {
        return useSemanticQuery({ topic: "sales", dimensions: ["sales.day", ...picked] });
      }
      Free({ picked: JSON.parse(localStorage.getItem("picked")) });
      fetch("/api/semantic-query", { method: "POST", body: { topic: "no text" } });
      useSemanticQuery({ topic: "sales", measures: endless() }); function endless() { for (;;); }`;
    expect(asksIn(text)).toEqual({
      "main.tsx:6, in part": ["sales: sales.day"],
      "main.tsx:7": [],
      "main.tsx:8": []
    });
  });

  it("is what a person may pick later: what the screen opens with is known", () => {
    const text = `${HOOK} import { useState } from "react";
      export function Report() {
        const [fields, pick] = useState(["sales.units"]);
        return useSemanticQuery({ topic: "sales", measures: fields });
      }`;
    expect(asksIn(text)).toEqual({ "main.tsx:5, in part": ["sales: sales.units"] });
  });

  it("is said where more ways than can be taken lead to names of their own", () => {
    const each = (text: (at: number) => string) => Array.from({ length: 9 }, (_, at) => text(at));
    const placeOf = (fields: string) =>
      Object.keys(asksIn(`${HOOK} useSemanticQuery({ topic: "a", measures: [${fields}] });`));
    const alike = each((at) => `window.b${at} ? "a.c${at}" : "a.d${at}"`).join();
    const own = each((at) => `\${window.b${at} ? "c" : "d"}`).join("");
    expect([placeOf(alike), placeOf(`\`a.${own}\``)]).toEqual([
      ["main.tsx:2"],
      ["main.tsx:2, in part"]
    ]);
  });

  it("is said of a whole file", () => {
    const { unread, asked } = readingOf({
      "src/main.tsx": `${HOOK} import "./broken"; useSemanticQuery({ topic: "a", measures: ["a.b"] });`,
      "src/broken.tsx": "const = useSemanticQuery();"
    });
    expect([unread, asked.length]).toEqual([["app/src/broken.tsx"], 1]);
  });

  it("is said of a file that no import leads to, where it asks through a function of the app", () => {
    const question = '{ topic: "a", measures: ["a.b"] }';
    const { asked, unreached } = readingOf({
      "src/main.tsx": `import { ask } from "./data"; import.meta.glob("./screens/*.tsx"); ask(${question});`,
      "src/data.ts": `export { useSemanticQuery as useModel } from "@oxy-hq/sdk";
        export const post = (path, body) => fetch(path, { body: JSON.stringify(body) });
        export const ask = (question) => post("/semantic-query", question);`,
      "src/screens/Notes.tsx": `import { post } from "../data"; post("/notes", ${question});`,
      "src/screens/Stock.tsx": `import { useModel } from "../data"; useModel(${question});`,
      "src/screens/Waste.tsx": `import { ask } from "../data"; ask(${question});`
    });
    expect(asked.map(({ spot }) => spot.path)).toEqual(["app/src/main.tsx"]);
    expect(unreached).toEqual(["app/src/screens/Stock.tsx", "app/src/screens/Waste.tsx"]);
  });

  it("is said of such files, too, where only they import what they ask through", () => {
    const [glob, question] = [
      'import.meta.glob("./screens/*.tsx");',
      '{ topic: "a", measures: ["a.b"] }'
    ];
    const texts = {
      "src/data.ts": `${HOOK} export const useRows = (question) => useSemanticQuery(question);`,
      "src/screens/Notes.tsx": 'import { useRows } from "../data"; export default () => null;',
      "src/screens/Stock.tsx": `import { useRows } from "../data"; useRows(${question});`
    };
    for (const main of [glob, `${HOOK} ${glob} useSemanticQuery(${question});`]) {
      const { unreached } = readingOf({ ...texts, "src/main.tsx": main });
      expect(unreached).toEqual(["app/src/data.ts", "app/src/screens/Stock.tsx"]);
    }
  });

  it("is SQL that the app writes itself: it is counted", () => {
    const { sqlTexts } = readingOf({
      "src/main.tsx": `const a = "SELECT id FROM notes"; const b = \`
        WITH t AS (SELECT 1) SELECT * FROM t WHERE id = \${window.id}\`; const c = "Select a day";`
    });
    expect(sqlTexts).toBe(2);
  });
});

describe("the part of an app that a question belongs to", () => {
  const screensIn = (text: string, path = "src/main.tsx") =>
    readingOf({ "src/main.tsx": "export {};", [path]: text }).asked[0]?.spot.screens.sort();

  it("is called what a person would call it", () => {
    const names = ["StockTable", "SKUList", "Top10Items", "sales"].map(inWords);
    expect(names).toEqual(["Stock table", "SKU list", "Top 10 items", "Sales"]);
  });

  it("is each screen that uses the hook, however far away, but not the app as a whole", () => {
    const hook = `${HOOK}
      const useStock = () => useSemanticQuery({ topic: "stock", measures: ["stock.units"] });
      const useBoth = () => [useStock(), 1];`;
    const table = "export const StockTable = memo(() => useBoth());";
    const card = "export function StockCard() { return useStock(); }";
    expect(screensIn(`${hook} ${table} ${card}`)).toEqual(["Stock card", "Stock table"]);
    expect(screensIn(`${hook} export function App() { useStock(); }`)).toEqual([]);
  });

  it("is one of its own server functions", () => {
    const text = `export default async function (req, ctx) {
      return ctx.semantic.query({ topic: "sales", measures: ["sales.units"] });
    }`;
    expect(screensIn(text, "functions/daily-mail.ts")).toEqual(["function daily-mail"]);
  });
});

describe("the apps of a repository", () => {
  const appsOf = (texts: Record<string, string>) => {
    const files = filesFrom(texts);
    return appsIn(files, new Resolver(files)).map(({ dir, name, paths }) => [dir, name, ...paths]);
  };

  it("are its folders with a manifest, but for those that are only an example", () => {
    const apps = appsOf({
      "apps/a/oxy-app.json": '{ "slug": "a", "name": "Orders" }',
      "apps/b/oxy-app.json": "{ broken",
      "apps/template/oxy-app.json": "{}",
      "apps/a/node_modules/x/oxy-app.json": "{}"
    });
    expect(apps).toEqual([
      ["apps/a", "Orders"],
      ["apps/b", "b"]
    ]);
  });

  it("are the folder above `public/`, where an older app keeps its manifest", () => {
    const apps = appsOf({
      "a/oxy-app.json": '{ "slug": "a" }',
      "a/public/oxy-app.json": '{ "slug": "left-behind" }',
      "b/public/oxy-app.json": '{ "slug": "b" }',
      "b/index.html": '<script src="/src/main.tsx"></script>',
      "b/src/main.tsx": ""
    });
    expect(apps).toEqual([
      ["a", "a"],
      ["b", "b", "b/src/main.tsx"]
    ]);
    expect(appsOf({ "public/oxy-app.json": '{ "slug": "c" }' })).toEqual([[".", "c"]]);
  });

  it("are a folder called `public` itself, where that has a package or a page of its own", () => {
    const apps = appsOf({
      "a/public/oxy-app.json": '{ "slug": "a" }',
      "a/public/package.json": "{}",
      "a/public/pages/home.tsx": "",
      "public/oxy-app.json": '{ "slug": "b" }',
      "public/index.html": '<script src="./main.js"></script>',
      "public/main.js": ""
    });
    expect(apps).toEqual([
      ["a/public", "a", "a/public/pages/home.tsx"],
      ["public", "b", "public/main.js"]
    ]);
  });

  it("are made of what their page and their functions lead to", () => {
    const apps = appsOf({
      "a/oxy-app.json": '{ "slug": "a" }',
      "a/page/index.html": '<script src="/customer-apps/shop/a/start.js?v=1"></script>',
      "a/page/start.js": 'import "./more.js";\nimport "react";',
      "a/page/more.js": 'export * from "../../shared/index.ts";',
      "a/page/drawings/old.html": '<script src="./old.js"></script>',
      "a/page/drawings/old.js": "",
      "a/functions/mail.ts": 'const x = await import("./lib/text");',
      "a/functions/lib/text.ts": "",
      "a/dist/start.js": "",
      "shared/index.ts": ""
    });
    const paths = ["functions/lib/text.ts", "functions/mail.ts", "page/more.js", "page/start.js"];
    expect(apps).toEqual([["a", "a", ...paths.map((path) => `a/${path}`), "shared/index.ts"]]);
  });
});
