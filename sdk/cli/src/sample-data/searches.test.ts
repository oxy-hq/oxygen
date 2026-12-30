/** What people type into a search box: one list of words, whatever a table calls them. */

import { expect, it, vi } from "vitest";
import { BUSY_MACHINE } from "../testing/own-app.js";
import { grouped, setOf, sharedWorld, sums, texts } from "./test-model.js";

vi.setConfig(BUSY_MACHINE);

const world = sharedWorld({
  views: {
    listings: { primary: { listing: "asin" }, dimensions: texts("asin", "product_name") },
    search_weeks: {
      description: "One row per listing per campaign per search term per week.",
      foreign: { listing: "asin", campaign: "campaign_id" },
      dimensions: { ...texts("asin", "campaign_id", "search_term"), week_start: "date" },
      measures: sums("clicks")
    },
    rankings: {
      description: "One row per listing per keyword.",
      foreign: { listing: "asin" },
      dimensions: texts("asin", "keyword"),
      measures: { organic_rank: "max" }
    },
    clicked: {
      description: "One row per search query.",
      foreign: { listing: "bought_asin" },
      dimensions: texts("search_query", "bought_asin")
    }
  }
});

it("a search is one of a list, whether a table calls it term, keyword or query", async () => {
  const ranked = await world.ask("rankings", ["asin", "keyword"]);
  for (const { keyword } of ranked) expect(keyword).toMatch(/^[a-z]+( [a-z]+){0,3}$/);
  const words = setOf(ranked, "keyword");
  const weeks = await world.ask("search_weeks", ["asin", "search_term"]);
  const queries = await world.ask("clicked", ["search_query", "bought_asin"]);
  for (const [rows, name] of [
    [weeks, "search_term"],
    [queries, "search_query"]
  ] as const) {
    const known = rows.filter((row) => words.has(row[name]));
    expect(rows.length).toBeGreaterThan(20);
    expect(known.length).toBeGreaterThan(rows.length * 0.8);
  }
  // It finds listings by the code they have everywhere, and few of them.
  const codes = setOf(await world.ask("listings", ["asin"]), "asin");
  expect(queries.filter((row) => !codes.has(row.bought_asin))).toEqual([]);
  for (const rows of grouped(ranked, "asin").values()) expect(rows.length).toBeLessThan(6);
});
