import { describe, expect, it } from "vitest";
import { inShort, partingOf, piecesOf, unusedJoins } from "./differences.js";
import type { Made, Piece } from "./made.js";
import { readQuery } from "./query.js";
import { tableOf } from "./select.js";
import { PLAIN, type Table } from "./sources.js";
import { sqlTokens } from "./tokens.js";

/** The query as a table, in which every name of a FROM is a table that nobody here fills. */
function tableIn(written: string): Table {
  const text = { path: "a.sql", written, lineAt: () => 1 };
  const place = { slot: "q", text, tableOf: () => PLAIN, pointedAt: () => [] };
  return tableOf(readQuery(sqlTokens(written)), place);
}

/** What the column `n` of a query is made of. */
const madeIn = (written: string): Made[] => tableIn(written).column("n");
const joinsIn = (now: string, was: string): Piece[] =>
  unusedJoins(piecesOf(madeIn(now)), piecesOf(madeIn(was)));

/** Where the column `n` is not made as before, as the report says it. */
const partedIn = (was: string, now: string): string[] =>
  partingOf(madeIn(now), madeIn(was)).map((each) => {
    const { where, was: before = "", now: after = "" } = inShort(each) ?? {};
    return `${where}: ${before} => ${after}`;
  });

describe("where two versions of a number part", () => {
  it.each([
    [
      "in its formula, that only hands a column on now",
      "SELECT units / 2 AS n FROM (SELECT units FROM sales)",
      "SELECT units AS n FROM (SELECT units FROM sales)",
      ["n: units / 2 => units"]
    ],
    [
      "in a formula behind it, however far",
      "WITH a AS (SELECT units AS u, day FROM sales), b AS (SELECT * EXCEPT (day) FROM a) SELECT sum(x.u) AS n FROM (SELECT * FROM b) x",
      "WITH a AS (SELECT units * 2 AS u, day FROM sales), b AS (SELECT * EXCEPT (day) FROM a) SELECT sum(x.u) AS n FROM (SELECT * FROM b) x",
      ["u: units => units * 2"]
    ],
    [
      "in the rows it is made of",
      "SELECT sum(units) AS n FROM (SELECT units, item FROM sales WHERE day > 1) GROUP BY item",
      "SELECT sum(units) AS n FROM (SELECT DISTINCT units, item FROM sales) GROUP BY item, day",
      ["GROUP BY: item => item, day", "DISTINCT:  => DISTINCT", "WHERE: day > 1 => "]
    ],
    [
      "in a table, and in the way others are joined to it",
      "SELECT units AS n FROM sales JOIN items USING (item), days d",
      "SELECT units AS n FROM old_sales JOIN items USING (item, shop), weeks d",
      [
        "FROM: sales => old_sales",
        "JOIN: items USING (item) => items USING (item, shop)",
        "CROSS JOIN: days d => weeks d"
      ]
    ],
    [
      "in one of several queries, by the place of the column behind a star",
      "WITH a AS (SELECT day, n, net FROM sales), b AS (SELECT day, pieces AS n, price AS net FROM old) SELECT * FROM a UNION ALL SELECT * FROM b",
      "WITH a AS (SELECT day, n, net FROM sales), b AS (SELECT day, price AS net, pieces AS n FROM old) SELECT * FROM a UNION ALL SELECT * FROM b",
      ["net:  => price", "n: pieces => "]
    ],
    [
      "in one of several queries, by the place of the column",
      "SELECT day, units AS n FROM a UNION ALL SELECT day, pieces FROM b",
      "SELECT day, units AS n FROM a UNION ALL SELECT day, pieces / 6 AS pieces FROM b",
      ["pieces: pieces => pieces / 6"]
    ],
    [
      "in a list of values, and in a query behind it",
      "WITH held (item) AS (VALUES ('a')), a AS (SELECT units AS u, item FROM sales) SELECT u * t.k AS n FROM a JOIN held USING (item) LEFT JOIN (VALUES (1)) AS t(k) ON true",
      "WITH held (item) AS (VALUES ('b')), a AS (SELECT units * 2 AS u, item FROM sales) SELECT u * t.k AS n FROM a JOIN held USING (item) LEFT JOIN (VALUES (2)) AS t(k) ON true",
      ["u: units => units * 2", "VALUES: (1) => (2)", "VALUES: ('a') => ('b')"]
    ],
    [
      "in one of two queries that say the same",
      "WITH a AS (SELECT u, i FROM s WHERE live), b AS (SELECT u, i FROM s WHERE live) SELECT a.u + b.u AS n FROM a JOIN b USING (i)",
      "WITH a AS (SELECT u, i FROM s WHERE live), b AS (SELECT u, i FROM s) SELECT a.u + b.u AS n FROM a JOIN b USING (i)",
      ["WHERE: live => "]
    ],
    [
      "in which rows a join leaves out",
      "SELECT units AS n FROM a LEFT JOIN b USING (day) WHERE b.day > 1",
      "SELECT units AS n FROM a JOIN b USING (day) WHERE b.day > 1",
      ["JOIN: LEFT JOIN b USING (day) => JOIN b USING (day)"]
    ],
    [
      "in how often the same rows are taken",
      "SELECT u AS n FROM s UNION ALL SELECT u FROM s",
      "SELECT u AS n FROM s UNION ALL SELECT u FROM s UNION ALL SELECT u FROM s",
      ["u:  => u", "FROM:  => s"]
    ],
    [
      "in which of two queries stands for which name",
      "WITH a AS (SELECT u, i FROM s WHERE day > 1), b AS (SELECT u, i FROM s WHERE day > 2) SELECT x.u / y.u AS n FROM a AS x JOIN b AS y ON true",
      "WITH a AS (SELECT u, i FROM s WHERE day > 1), b AS (SELECT u, i FROM s WHERE day > 2) SELECT x.u / y.u AS n FROM b AS x JOIN a AS y ON true",
      ["FROM: a AS x => b AS x", "JOIN: b AS y ON true => a AS y ON true"]
    ],
    [
      "in which of two like tables it is taken from",
      "SELECT x.u AS n FROM s JOIN t AS x ON x.i = s.a JOIN t AS y ON y.i = s.b",
      "SELECT y.u AS n FROM s JOIN t AS x ON x.i = s.a JOIN t AS y ON y.i = s.b",
      ["n: x.u => y.u"]
    ],
    [
      "in which of the names of a list it takes",
      "SELECT t.a AS n FROM unnest(held) AS t(a, b)",
      "SELECT t.b AS n FROM unnest(held) AS t(a, b)",
      ["n: t.a => t.b"]
    ]
  ])("is %s", (_, was, now, parted) => {
    expect(partedIn(was, now)).toEqual(parted);
  });

  it.each(["y.n", "y.*", "(x.u - y.u) / y.u AS n", "x.u + z.u - y.u AS n"])(
    "is in which week it is of, where one query stands for all of them: %s",
    (own) => {
      const weeks = `WITH w AS (SELECT u, i, n FROM s) SELECT ${own} FROM w AS x, w AS y, w AS z WHERE y.i = x.i - 7 AND z.i = x.i - 14`;
      expect(partedIn(weeks, weeks.replace("y.", "x."))).toHaveLength(1);
      expect(partedIn(weeks, weeks.replace("y.", "z."))).toHaveLength(1);
    }
  );

  it.each([
    "SELECT shop AS d, sum(units) AS n FROM sales GROUP BY 1",
    "SELECT shop AS d, sum(units) AS n FROM sales GROUP BY ALL",
    "SELECT DISTINCT shop AS d, units AS n FROM sales",
    "SELECT count(*) AS n FROM (SELECT DISTINCT * FROM (SELECT shop AS d FROM sales))",
    "SELECT shop AS d, units AS n FROM sales UNION SELECT day, units FROM old",
    "SELECT DISTINCT ON (item) units AS n FROM sales ORDER BY item, shop",
    "SELECT *, shop AS d, units AS n FROM sales ORDER BY 3 LIMIT 1",
    "WITH a (n, day) AS (SELECT shop AS s, town AS t FROM sales) SELECT n FROM a",
    "FROM (SELECT * FROM sales UNION ALL SELECT * FROM old) AS a(shop, town) SELECT shop AS n",
    "SELECT n FROM (SELECT day, shop * 2 AS n FROM sales) AS a(item)",
    "SELECT max(b.shop - c.shop) AS n FROM a, b, c",
    "SELECT a.u AS n FROM a JOIN b ON left(a.shop, 3) = b.k",
    "SELECT a.u AS n FROM a LEFT ANTI JOIN b ON b.k = a.shop",
    "SELECT units AS n FROM a WHERE item IS DISTINCT FROM b AND item IN (SELECT shop AS i FROM gone)",
    "SELECT (SELECT max(u) FROM t WHERE t.day = q.d) AS n FROM (SELECT shop AS d FROM sales) q",
    "SELECT (SELECT max(u) FROM (SELECT u, day FROM t) WHERE day = d) AS n FROM (SELECT shop AS d FROM sales)",
    "SELECT units AS n FROM (SELECT units, shop AS d FROM sales) WHERE item = 'it\\'s' AND d > 'a'",
    "SELECT units AS n FROM sales CROSS JOIN (SELECT unnest(shop) AS day FROM days)",
    "SELECT n FROM (SELECT * EXCLUDE (day) REPLACE (shop AS n) FROM sales)",
    "SELECT n FROM (SELECT * RENAME (shop AS n) FROM sales)",
    "SELECT max AS n FROM (SELECT max(shop) FROM sales)",
    "SELECT n FROM (SELECT max(COLUMNS('n|shop')) AS \"\\0\" FROM sales)",
    "SELECT shop * 2 AS d, d + 1 AS n FROM sales",
    "(SELECT shop AS n FROM a) UNION ALL (SELECT n FROM b)",
    "SELECT n FROM (SELECT 1 AS n, 2 AS k UNION ALL BY NAME SELECT day AS k, shop AS n FROM b)",
    "SELECT n FROM (SELECT * FROM a UNION ALL SELECT day, shop * 2 AS units FROM b)",
    "SELECT n FROM (SELECT shop AS a FROM sales) n",
    "SELECT n FROM (SELECT shop AS g, a, k FROM t) PIVOT (max(a) FOR k IN ('n'))",
    "SELECT q.u AS n FROM (SELECT u, shop AS d FROM t) q NATURAL JOIN (SELECT d, v FROM w) r",
    "SELECT q.a AS n FROM ((SELECT shop AS a, k FROM t) q JOIN u ON q.k = u.k)"
  ])("is in a column that tells the rows apart, or is meant by its place: %s", (was) => {
    const now = was.replace("shop", "#").replace("town", "shop").replace("#", "town");
    expect(partedIn(was, now)).toHaveLength(1);
  });

  it.each([
    [
      "the way it is written",
      "SELECT SUM(units)   AS n FROM sales JOIN days USING (day) WHERE shop != 'a'",
      "select sum( units ) n from sales inner join days using (day) where shop <> 'a' -- all of them"
    ],
    [
      "what its sources are called, nor a query in between",
      "WITH a AS (SELECT units FROM sales) SELECT sum(a.units) AS n FROM a",
      "WITH b AS (SELECT s.units FROM sales AS s) SELECT sum(t.units) AS n FROM (SELECT units FROM b) t"
    ],
    [
      "the columns beside it, and an order",
      "SELECT cost AS c, q.units AS n FROM (SELECT DISTINCT ON (item) cost, units FROM sales) AS q(cost)",
      "SELECT q.units AS n, cost * 2 AS c FROM (SELECT DISTINCT ON (item) cost + 1 AS cost, units FROM sales) AS q(cost) ORDER BY c"
    ],
    [
      "what a column is called on the way",
      "SELECT sum(q.units) / max(k) AS n FROM (SELECT units, k, item FROM sales) q JOIN items i ON i.id = q.item",
      "SELECT sum(u) / max(q.m) AS n FROM (SELECT units AS u, k AS m, item AS id FROM sales) q JOIN items i ON i.id = q.id"
    ]
  ])("is not %s", (_, was, now) => {
    expect(partedIn(was, now)).toEqual([]);
  });

  it.each([
    "SELECT day, units AS n FROM (SELECT day, sum(units) AS units FROM t GROUP BY day)",
    "SELECT day, n FROM (SELECT n AS day, day AS n FROM t)",
    "SELECT i.day, s.n FROM (SELECT n, day FROM s) s JOIN (SELECT day FROM t) i USING (day)"
  ])("is told whichever column of a query somebody asked for before: %s", (query) => {
    const [one, other] = [tableIn(query), tableIn(query)];
    expect(partingOf(one.column("day"), other.column("n"))).not.toEqual([]);
    expect(partingOf(one.column("n"), other.column("n"))).toEqual([]);
  });

  it("is not in one row that stands beside all others, when it takes nothing from it", () => {
    const beside = (own: string): string => `SELECT units AS n FROM sales, (${own}) AS b`;
    /** Where it says something else than before, and where there was none before. */
    const isParted = (own: string): boolean[] => {
      const other = own.replace("items", "crates").replace(" + 1", " + 2");
      const before = [beside(other), "SELECT units AS n FROM sales"];
      return before.map((was) => partedIn(was, beside(own)).length > 0);
    };
    const one = ["SELECT max(day) + 1 AS d FROM items WHERE live", "SELECT 1 + 1 AS d"];
    expect(one.flatMap(isParted)).toEqual([false, false, false, false]);
    const several = [
      "SELECT max(day) AS d FROM items GROUP BY shop",
      "SELECT max(day) OVER () AS d FROM items",
      "SELECT (SELECT max(day) FROM days) AS d FROM items",
      "SELECT generate_series(1, max(day)) AS d FROM items"
    ];
    expect(several.flatMap(isParted)).not.toContain(false);
    // What is taken from the row rests on it.
    const taken = "SELECT b.d AS n FROM sales, (SELECT max(day) AS d FROM items) AS b";
    expect(partedIn(taken, taken.replace("items", "crates"))).toEqual(["FROM: items => crates"]);
  });

  it("is told without a reason when there is none to show", () => {
    const [now, live] = ["SELECT a AS n FROM t", "SELECT b AS n FROM t"].map(madeIn);
    expect(partingOf(now ?? [], live ?? [], () => false)).toEqual([{}]);
  });
});

describe("a LEFT JOIN that a number takes nothing from", () => {
  const joined = (more: string, column = "units") =>
    `SELECT ${column} AS n FROM sales s LEFT JOIN LATERAL (SELECT item, max(cost) AS cost FROM items ${more}) i ON i.item = s.item`;

  it("is told apart from what the number is made of, when it finds other rows than before", () => {
    const [before, after] = [joined("GROUP BY item"), joined("GROUP BY item, day")];
    expect(partedIn(before, after)).toEqual([]);
    expect(joinsIn(after, before).map(({ slot }) => slot)).toEqual(["q i"]);
    // What it is joined by decides its rows, and the cost that it brings as well does not.
    const all = joined("");
    expect(joinsIn(all.replace("SELECT item", "SELECT code AS item"), all)).toHaveLength(1);
    expect(joinsIn(all.replace("max(cost)", "min(cost)"), all)).toEqual([]);
    // So does what stands on the other side of it, though the name of a column behind it says nothing.
    const weeks =
      "WITH w AS (SELECT units, i FROM s) SELECT x.units AS n FROM w x JOIN w y ON y.i = x.i LEFT JOIN items ON k = x.i";
    expect(joinsIn(weeks.replace("k = x.i", "k = y.i"), weeks)).toHaveLength(1);
    const last =
      "SELECT s.n FROM sales s, (SELECT max(day) AS d FROM days) c LEFT JOIN items i ON i.day = c.d";
    expect(partedIn(last, last.replace("max", "min"))).toEqual([]);
    expect(joinsIn(last.replace("max", "min"), last)).toHaveLength(1);
  });

  it("is not taken from by the words of SQL itself, types and units, nor by a query beside it", () => {
    const own =
      "CASE WHEN s.day IS NOT NULL THEN CAST(due AS DATE) ELSE DATE '2026-01-01' + INTERVAL 1 DAY END";
    const from = (...joins: string[]) =>
      `SELECT ${own} AS n FROM ${["sales s", ...joins].join(" LEFT JOIN ")}`;
    const days = "(SELECT shop AS key, due FROM days) a ON a.key = s.key";
    const [items, shops] = [
      "items i ON i.item = s.item",
      "(SELECT key FROM shops) o ON o.key = s.key"
    ];
    const again = days.replace("a ON a.", "b ON b.");
    expect(partedIn(from(days), from(items, shops, days, again))).toEqual([]);
  });

  it("is told for itself where it stands behind another one", () => {
    const inside = (more: string) =>
      joined(`x ${more}GROUP BY x.item`).replace("item, max(cost) AS cost", "x.item");
    const crates = inside("LEFT JOIN crates ON crates.item = x.item ");
    expect(joinsIn(crates, inside("")).map(({ slot }) => slot)).toEqual(["q i crates"]);
  });

  it("is part of the number that takes something from it", () => {
    const [was, now] = ["GROUP BY item", "GROUP BY item, day"].map((more) => joined(more, "cost"));
    expect(partedIn(was ?? "", now ?? "")).toEqual(["GROUP BY: item => item, day"]);
  });
});

describe("the columns of a query", () => {
  it("are missing where a name is none of all that are known around it", () => {
    const missing = (written: string) =>
      piecesOf(tableIn(`WITH t AS (SELECT a, k FROM x), u AS (SELECT b FROM x) ${written}`).all())
        .flatMap((piece) => piece.missing?.() ?? [])
        .sort();
    expect(missing("SELECT a, gone, t.old AS b, b + 1 AS c FROM t")).toEqual(["gone", "old"]);
    // In a query of its own, the names of the one around it are there as well.
    expect(missing("SELECT (SELECT max(b) FROM u WHERE b < a AND k = m) AS n FROM t")).toEqual([
      "m"
    ]);
    expect(missing("SELECT gone, day FROM t JOIN sales USING (a)")).toEqual([]);
    expect(missing("SELECT a FROM t JOIN u ON u.c = t.a")).toEqual(["c"]);
  });

  it("are not missing where the words beside a name say that it is none", () => {
    const names = [
      "sum(a) OVER w",
      "last_value(a IGNORE NULLS) OVER (ORDER BY k)",
      "extract(year FROM k)",
      "CAST(k AS TIMESTAMP WITH TIME ZONE)",
      "MAP {'a': a}",
      "list_transform(a, x -> x + 1)",
      "array_agg(a, nulls_first := true)",
      "t.*"
    ];
    const query = `SELECT ${names.join(", ")} FROM t WINDOW w AS (PARTITION BY k)`;
    const table = tableIn(`WITH t AS (SELECT a, k FROM x) ${query}`);
    expect(piecesOf(table.all()).flatMap((piece) => piece.missing?.() ?? [])).toEqual([]);
  });

  it("are known where it names them all, by name or by a star over those that do", () => {
    const names = (written: string) =>
      tableIn(written).names && [...(tableIn(written).names ?? [])];
    expect(names("SELECT a, b + 1 AS c, t.month FROM t")).toEqual(["a", "c", "month"]);
    expect(names("WITH x AS (SELECT a, b FROM t) SELECT * EXCEPT (a) FROM x")).toEqual(["b"]);
    const some = ["SELECT a, t.* FROM t", "SELECT now() FROM t", "SELECT a IS NULL FROM t"];
    expect(some.map(names)).toEqual([undefined, undefined, undefined]);
  });
});
