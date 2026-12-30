/** What a view's own SQL says about its rows. */

import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";
import { BUSY_MACHINE } from "../testing/own-app.js";
import { loadDataModel } from "./data-model.js";
import { type Database, openDatabase } from "./database.js";
import { CHRISTMAS, ownModel } from "./test-model.js";
import { type ViewSql, viewSqls } from "./view-sql.js";

vi.setConfig(BUSY_MACHINE);

describe("a view's own SQL", () => {
  let database: Database;
  beforeAll(async () => {
    database = await openDatabase(CHRISTMAS);
  });
  afterAll(() => database.close());

  const read = async (sql: string): Promise<ViewSql> => {
    const { workspace } = ownModel({ views: { one: { sql } } });
    return (await viewSqls(loadDataModel(workspace), database)).get("one") as ViewSql;
  };

  it("says which columns the key is put together from", async () => {
    const { joined } = await read(
      "SELECT sku || '|' || strftime(day, '%Y') AS row_key, sku, day FROM shop.sales"
    );
    expect(joined.get("row_key")).toEqual(["sku", "day"]);
  });

  it("says the words a CASE gives, also through a part it is taken from", async () => {
    const { words } = await read(`
      WITH sorted AS (SELECT id, CASE WHEN n > 5 THEN 'many' WHEN n > 0 THEN 'few' END AS how_many
        FROM shop.items)
      SELECT id, how_many AS amount, CASE WHEN id > 5 THEN 1 ELSE 0 END AS flag FROM sorted
      UNION ALL SELECT id, 'a bill' AS how_many, 0 AS flag FROM shop.bills`);
    expect(words.get("amount")).toEqual(["many", "few"]);
    expect(words.has("flag")).toBe(false);
  });

  it("says what it calls the columns of its source", async () => {
    const { calls } = await read("SELECT trim(item_no) AS item_number, name FROM shop.lines");
    expect(calls).toEqual([["item_no", "item_number"]]);
  });

  it("may have ClickHouse's words, and says nothing when nobody can read it", async () => {
    const { words } = await read(
      "SELECT day, if(n > 1, 'a', 'b') AS x, CASE WHEN n > 1 THEN 'a' ELSE 'b' END AS sort FROM t FINAL"
    );
    expect(words.get("sort")).toEqual(["a", "b"]);
    expect(await read("SELECT FROM WHERE")).toBeUndefined();
  });
});
