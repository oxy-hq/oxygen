/** What is read out of an app's own files: its texts, its SQL, and the words its migrations list. */

import { describe, expect, it } from "vitest";
import { textsIn } from "./source-texts.js";
import { ownModel } from "./test-model.js";
import { listedWords, writtenSql } from "./written-sql.js";

describe("the texts of a source file", () => {
  it("are what stands in quotes and backticks, and nothing out of a comment", () => {
    const source = [
      `const one = "first"; // no "word" of this`,
      "/* nor `that` */ const two = 'second';",
      "const three = `third`;",
      // A quote that is never closed ends with its line.
      "<p>Don't</p>",
      'const four = "fourth";'
    ].join("\n");
    expect(textsIn(source)).toEqual(["first", "second", "third", "fourth"]);
  });

  it("keep a template that holds others in one piece, beside those others", () => {
    // biome-ignore lint/suspicious/noTemplateCurlyInString: the source of an app
    const source = 'const sql = `SELECT a FROM t ${old ? `WHERE x = "1"` : ""} LIMIT 5`;';
    const texts = textsIn(source);
    expect(texts.at(-1)).toMatch(/^SELECT a FROM t .* LIMIT 5$/);
    expect(texts).toContain('WHERE x = "1"');
  });

  it("are not lost behind a pattern with a quote in it, or behind a division", () => {
    expect(textsIn(`text.replace(/'/g, "");\nconst sql = "after";`)).toEqual(["", "after"]);
    expect(textsIn(`const half = width / 2; const sql = "after"; // a / b`)).toEqual(["after"]);
  });
});

describe("the SQL an app sends", () => {
  /** An app without a data model, by its files. */
  const sqlIn = (files: Record<string, string>): string[][] =>
    writtenSql(ownModel({ views: {}, files }).dir);

  it("is read with the table names its constants stand for", () => {
    const [ways = []] = sqlIn({
      "src/names.ts": 'export const ORDERS = "books.orders";',
      // biome-ignore lint/suspicious/noTemplateCurlyInString: the source of an app
      "src/page.ts": "const sql = `SELECT total FROM ${ORDERS} WHERE state = ${state}`;"
    });
    expect(ways[0]).toBe("SELECT total FROM books.orders WHERE state = NULL");
  });

  it("is not looked for in tests, in what is built, or in a text that reads nothing", () => {
    const sql = 'const sql = "SELECT a FROM t";';
    const files = {
      "src/page.test.ts": sql,
      "dist/page.js": sql,
      "node_modules/x/index.js": sql,
      "src/words.ts": 'const text = "Select a store";'
    };
    expect(sqlIn(files)).toEqual([]);
  });
});

it("the words of a column are those that a migration lists behind it", () => {
  const lists = listedWords([
    `CREATE TABLE IF NOT EXISTS shop_app.visits (
      channel VARCHAR NOT NULL, -- walk_in | online | phone
      status VARCHAR, -- open | done
      month VARCHAR -- the month it was in
    );`
  ]);
  expect(Object.fromEntries(lists)).toEqual({
    "shop_app.visits.channel": ["walk_in", "online", "phone"],
    channel: ["walk_in", "online", "phone"],
    // Every table has a status of its own.
    "shop_app.visits.status": ["open", "done"]
  });
});
