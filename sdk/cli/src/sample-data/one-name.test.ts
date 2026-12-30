/** One thing has one code and one name, however many systems and tables speak of it. */

import { beforeAll, describe, expect, it, vi } from "vitest";
import { BUSY_MACHINE } from "../testing/own-app.js";
import { firmName } from "./names.js";
import { grouped, type Row, setOf, sharedWorld, sums, texts } from "./test-model.js";

vi.setConfig(BUSY_MACHINE);

const world = sharedWorld({
  views: {
    listings: {
      primary: { listing: "sku" },
      dimensions: { sku: { type: "string", samples: ["CS-1001"] }, ...texts("asin", "item_name") }
    },
    ledger: {
      description: "One row per SKU, location and day.",
      foreign: { listing: "sku", location: "location_id" },
      dimensions: { ...texts("sku", "location_id", "asin", "title"), day: "date" },
      measures: sums("units")
    },
    profit_lines: {
      description: "One line per ASIN, SKU, channel and month.",
      foreign: { product: "asin", listing: "sku", family: "parent_asin" },
      dimensions: {
        month: "date",
        ...texts("asin", "sku", "title", "parent_asin", "parent_title"),
        channel: { type: "string", samples: ["Marketplace", "Wholesale", "Own shop"] }
      },
      measures: sums("sales")
    },
    families: {
      primary: { family: "parent_asin" },
      dimensions: texts("parent_asin", "parent_title")
    },
    bulk_sheet: {
      description: "One row per ad and product that it targets.",
      foreign: { ad: "ad_id", target_product: "target_product_id" },
      dimensions: texts(
        "ad_id",
        "target_product_id",
        "target_product_name",
        "sku",
        "asin",
        "title"
      ),
      measures: sums("clicks")
    },
    buying_list: {
      primary: { buying_sku: "sku" },
      dimensions: {
        ...texts("sku", "asin", "product_description", "shop_sku_uk_app"),
        shop_sku_uk_web: { type: "string", synonyms: ["our web code"] },
        substitute_sku: { type: "string", description: "The SKU that takes its place." },
        rival_asins: { type: "string", description: "Rivals, a space between them." },
        oldest_po_number: {
          type: "string",
          description: "PO number of the order that waits longest."
        }
      }
    },
    purchase_orders: {
      primary: { purchase_order: "purchase_order_id" },
      dimensions: {
        purchase_order_id: "string",
        po_number: { type: "string", description: "The number people quote, e.g. `PO7120`." }
      }
    },
    web_prices: {
      primary: { web_listing: "web_sku" },
      dimensions: {
        web_sku: { type: "string", samples: ["WEB-031CA"], synonyms: ["Our web code"] }
      },
      measures: { price: "average" }
    },
    // The kit and its parts are listings.
    kit_times: { primary: { listing: "kit_id" }, dimensions: texts("kit_id", "sku") },
    kit_contents: {
      primary: { kit_part: "kit_part" },
      foreign: { listing: "part_id" },
      dimensions: {
        ...texts("kit_part", "kit_id", "part_id"),
        kit: { type: "string", description: "SKU of the kit." },
        part: { type: "string", description: "The shop's SKU of the part, not its name." },
        units_per_kit: "number"
      },
      sql: "SELECT kit_id || '|' || part_id AS kit_part, kit_id, part_id FROM books.recipes"
    },
    kit_jobs: {
      primary: { job: "job_id" },
      dimensions: { job_id: "string", kit: { type: "string", description: "The SKU of the kit." } }
    },
    stores: {
      primary: { store: "store_id" },
      dimensions: texts("store_id", "store_name"),
      // The tills have their own word for a store.
      sql: "SELECT branch_guid AS store_id, branch_title AS store_name FROM tills.branches"
    },
    store_scores: {
      description: "One row per store per month per measure.",
      primary: { score: "score_key" },
      foreign: { store: "store_id" },
      dimensions: {
        score_key: {
          type: "string",
          expr: "CONCAT(store_id, '|', CAST(month AS VARCHAR), '|', metric)"
        },
        store_id: "string",
        store: { type: "string", description: "Without the chain: 'Elm Grove'." },
        month: "date",
        metric: { type: "string", samples: ["labor", "voids"] }
      }
    },
    // Nothing says whose the key of the store is.
    journal: {
      description: "One row per entry in the journal.",
      primary: { entry: "entry_id" },
      dimensions: texts("entry_id", "store_id", "store_name")
    },
    store_map: {
      description: "Which store of the books is which store of the tills.",
      primary: { map_row: "map_key" },
      foreign: { store: "store_id" },
      dimensions: {
        ...texts("store_id", "books_id", "books_store_name"),
        map_key: { type: "string", expr: "CONCAT(books_id, '|', store_id)" }
      }
    },
    // The map of the till says it the other way round: which store each till is in.
    till_map: {
      primary: { till: "till_id" },
      foreign: { store: "store_id" },
      dimensions: {
        ...texts("till_id", "store_id"),
        branch: { type: "string", description: "Store id of the branch the till is in." }
      }
    },
    tills: { primary: { till: "till_id" }, dimensions: texts("till_id", "opened_by") },
    vendors: { primary: { vendor: "vendor_no" }, dimensions: texts("vendor_no", "vendor_name") }
  },
  // What only the app's own SQL tells of: other systems, with their own words.
  files: {
    "src/queries.ts": `
      export const firms = \`SELECT vendor_no, displayname FROM books.vendor\`;
      export const paid = \`SELECT entity_ref__name, merchant_legal_name FROM books.purchases\`;
      export const lines = \`
        SELECT l.invoice_number, l.line_no, l.upc, l.description, l.pack_size, l.size, l.unit_price
        FROM farm.invoice_lines l JOIN farm.invoices i ON i.invoice_number = l.invoice_number\`;
    `
  }
});

/** What `rows` say of each thing, when they say one thing of each: else the test fails. */
function saidOf(rows: Row[], key: string, ...names: string[]): Map<unknown, string> {
  const said = [...grouped(rows, key)].map(([code, own]): [unknown, string] => {
    const all = new Set(own.map((row) => names.map((name) => row[name]).join(" | ")));
    expect([code, all.size]).toEqual([code, 1]);
    return [code, [...all].join()];
  });
  expect(said.length).toBeGreaterThan(5);
  return new Map(said);
}

describe("goods with several codes", () => {
  let listings: Row[];
  beforeAll(async () => {
    listings = await world.ask("listings", ["sku", "asin", "item_name"]);
  });

  it.each([
    ["ledger", "title"],
    ["profit_lines", "title"],
    ["bulk_sheet", "title"],
    ["buying_list", "product_description"]
  ])("have one name and one other code in every table: %s", async (table, name) => {
    const own = saidOf(listings, "sku", "asin", "item_name");
    const there = saidOf(await world.ask(table, ["sku", "asin", name]), "sku", "asin", name);
    for (const [sku, said] of there) expect([sku, said]).toEqual([sku, own.get(sku)]);
  });

  it("have a line for each channel, and one family with one name", async () => {
    const names = ["asin", "channel", "parent_asin", "parent_title"];
    const lines = await world.ask("profit_lines", names, ["sales"]);
    expect(lines).toHaveLength(3 * setOf(listings, "asin").size);
    saidOf(lines, "asin", "parent_asin");
    const families = await world.ask("families", ["parent_asin", "parent_title"]);
    const own = saidOf(families, "parent_asin", "parent_title");
    expect(saidOf(lines, "parent_asin", "parent_title")).toEqual(own);
  });

  it("are not what stands beside them, in their place or against them", async () => {
    const alike = async (table: string, one: string, other: string): Promise<number> => {
      const rows = await world.ask(table, [one, other]);
      return rows.filter((row) => row[one] === row[other]).length / rows.length;
    };
    expect(await alike("buying_list", "sku", "substitute_sku")).toBeLessThan(0.1);
    expect(await alike("buying_list", "asin", "rival_asins")).toBeLessThan(0.1);
    expect(await alike("bulk_sheet", "title", "target_product_name")).toBeLessThan(0.1);
  });

  it("have one more code in each country and channel, which finds their price there", async () => {
    const sheet = await world.ask("buying_list", ["shop_sku_uk_app", "shop_sku_uk_web"]);
    const codes = setOf(sheet, "shop_sku_uk_app");
    expect([...codes].filter((code) => !/^[A-Z]+-\d+$/.test(String(code)))).toEqual([]);
    expect(codes.size).toBe(listings.length);
    const prices = await world.ask("web_prices", ["web_sku"], ["price"]);
    expect(setOf(prices, "web_sku")).toEqual(setOf(sheet, "shop_sku_uk_web"));
  });

  it("are kits of two parts or more, and no kit is a part", async () => {
    const recipes = await world.ask("kit_contents", ["kit_id", "part_id", "units_per_kit"]);
    const known = await world.ask("kit_times", ["kit_id", "sku"]);
    expect(setOf(known, "sku")).toEqual(setOf(listings, "sku"));
    const [kits, codes] = [grouped(recipes, "kit_id"), setOf(known, "kit_id")];
    expect(kits.size).toBeGreaterThan(5);
    for (const [kit, parts] of kits) {
      expect(codes).toContain(kit);
      expect(setOf(parts, "part_id").size).toBeGreaterThan(1);
    }
    for (const { part_id: part } of recipes) {
      expect([part, codes.has(part), kits.has(part)]).toEqual([part, true, false]);
    }
  });

  it("go by the code that a column is said to hold, whatever it is called", async () => {
    const lines = await world.ask("kit_contents", ["kit_id", "part_id", "kit", "part"]);
    const skus = setOf(listings, "sku");
    for (const line of lines) {
      expect([line, skus.has(line.kit), skus.has(line.part)]).toEqual([line, true, true]);
    }
    expect(saidOf(lines, "kit", "kit_id").size).toBe(setOf(lines, "kit_id").size);
    const known = await world.ask("kit_times", ["kit_id", "sku"]);
    const own = saidOf(known, "kit_id", "sku");
    for (const { kit_id: id, kit } of lines) expect([id, kit]).toEqual([id, own.get(id)]);
    const jobs = setOf(await world.ask("kit_jobs", ["job_id", "kit"]), "kit");
    expect([jobs.size > 5, [...jobs].filter((kit) => !skus.has(kit))]).toEqual([true, []]);
    const orders = setOf(await world.ask("purchase_orders", ["po_number"]), "po_number");
    const oldest = setOf(await world.ask("buying_list", ["oldest_po_number"]), "oldest_po_number");
    expect([oldest.size > 5, [...oldest].filter((one) => !orders.has(one))]).toEqual([true, []]);
    const tills = await world.ask("till_map", ["store_id", "branch"]);
    expect(tills.length).toBeGreaterThan(5);
    for (const { store_id: store, branch } of tills) expect(branch).toBe(store);
  });

  it("have one name, one pack and nearly one price for the code on their box", async () => {
    const lines = await world.read(`SELECT invoice_number, line_no, upc, description, pack_size,
      size, unit_price FROM farm.invoice_lines`);
    const goods = saidOf(lines, "upc", "description", "pack_size", "size");
    expect(goods.size).toBeLessThan(lines.length / 5);
    expect([...goods.keys()].filter((code) => !/^\d{12}$/.test(String(code)))).toEqual([]);
    for (const own of grouped(lines, "upc").values()) {
      const prices = own.map((row) => Number(row.unit_price));
      expect(Math.max(...prices) / Math.min(...prices)).toBeLessThan(1.35);
    }
    for (const own of grouped(lines, "invoice_number").values()) {
      const places = own.map((row) => Number(row.line_no)).sort((a, b) => a - b);
      expect(places).toEqual(places.map((_, at) => at + 1));
    }
  });
});

describe("a store or a firm", () => {
  it.each([
    ["store_scores", "store"],
    ["journal", "store_name"],
    ["store_map", "books_store_name"]
  ])("has one name beside its key in every table: %s", async (table, name) => {
    const stores = await world.ask("stores", ["store_id", "store_name"]);
    const there = await world.ask(table, ["store_id", name]);
    expect(saidOf(there, "store_id", name)).toEqual(saidOf(stores, "store_id", "store_name"));
  });

  it("is in a map between two systems once, unless the map is one of the other system's keys", async () => {
    const [map, stores] = [
      await world.ask("store_map", ["map_key", "store_id"]),
      await world.ask("stores", ["store_id"])
    ];
    expect(map.length).toBe(stores.length);
    const tills = await world.ask("till_map", ["till_id", "store_id"]);
    expect(setOf(tills, "till_id")).toEqual(
      setOf(await world.ask("tills", ["till_id"]), "till_id")
    );
  });

  it("has the data model's name in a table that only SQL tells of", async () => {
    const known = await world.ask("vendors", ["vendor_no", "vendor_name"]);
    // The app's own files speak of the first, and only this question of the second.
    for (const name of ["displayname", "name"]) {
      const firms = `SELECT vendor_no, ${name} AS vendor_name FROM books.vendor ORDER BY 1`;
      expect(await world.read(firms)).toEqual(known);
    }
    // A person who is paid is a firm, whatever the books call him.
    const paid = "SELECT entity_ref__name AS a, merchant_legal_name AS b FROM books.purchases";
    const firms = new Set(Array.from({ length: 40 }, (_, at) => firmName(at + 1)));
    const said = (await world.read(paid)).flatMap(({ a, b }) => [a, b]);
    expect([said.length > 10, said.filter((name) => !firms.has(String(name)))]).toEqual([true, []]);
    // Also in another system, with its own words for both.
    const stores = "SELECT branch_guid AS id, branch_title AS name FROM tills.branches";
    const own = saidOf(
      await world.ask("stores", ["store_id", "store_name"]),
      "store_id",
      "store_name"
    );
    expect(saidOf(await world.read(stores), "id", "name")).toEqual(own);
  });
});
