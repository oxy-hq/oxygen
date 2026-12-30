/** A page on ads shows a campaign on every tab: what it spent is one number, however it is cut. */

import { beforeAll, describe, expect, it, vi } from "vitest";
import { BUSY_MACHINE } from "../testing/own-app.js";
import { grouped, type Row, sharedWorld, sums, texts, total } from "./test-model.js";

vi.setConfig(BUSY_MACHINE);

const RESULTS = ["impressions", "clicks", "total_cost", "purchases", "sales"];
const SETTINGS = {
  campaign_status: { type: "string", samples: ["ENABLED", "PAUSED"] },
  daily_budget: { type: "number", description: "The campaign's daily budget today." }
};

const world = sharedWorld({
  views: {
    campaigns: {
      description: "One row per campaign, with its settings today and what it got in 30 days.",
      primary: { campaign: "campaign_id" },
      dimensions: { ...texts("campaign_id", "campaign_name"), ...SETTINGS },
      measures: sums(...RESULTS)
    },
    placements: {
      description: "One row per campaign and placement, what it got in 30 days.",
      foreign: { campaign: "campaign_id" },
      dimensions: {
        campaign_id: "string",
        placement: { type: "string", samples: ["top", "rest", "product_pages"] }
      },
      measures: sums(...RESULTS)
    },
    targets: {
      description: "One row per target of an ad, with its bid today and what it got in 30 days.",
      primary: { target: "target_id" },
      dimensions: { ...texts("target_id", "campaign_id"), ...SETTINGS, unit_price: "number" },
      measures: sums(...RESULTS)
    }
  }
});

describe("a campaign", () => {
  let campaigns: Row[];
  let targets: Row[];
  beforeAll(async () => {
    const settings = ["campaign_id", "campaign_status", "daily_budget"];
    campaigns = await world.ask("campaigns", settings, RESULTS);
    targets = await world.ask("targets", ["target_id", ...settings], RESULTS);
  });

  it("spent and sold what its targets did and what its placements did, to the cent", async () => {
    expect(campaigns.length).toBeGreaterThan(20);
    expect(targets.length).toBeGreaterThan(2 * campaigns.length);
    const placements = await world.ask("placements", ["campaign_id", "placement"], RESULTS);
    const [byTarget, byPlace] = [targets, placements].map((rows) => grouped(rows, "campaign_id"));
    for (const campaign of campaigns) {
      for (const parts of [byTarget, byPlace].map((all) => all?.get(campaign.campaign_id) ?? [])) {
        const added = RESULTS.map((name) => total(parts, name));
        expect(added).toEqual(RESULTS.map((name) => total([campaign], name)));
      }
    }
  });

  it("has one budget and one state, also on the rows of its targets", () => {
    const own = grouped(campaigns, "campaign_id");
    for (const { campaign_id: id, campaign_status: status, daily_budget: budget } of targets) {
      expect(own.get(id)?.[0]).toMatchObject({ campaign_status: status, daily_budget: budget });
    }
  });

  it("has targets that show more than they are clicked, and sell nothing without an order", () => {
    const paid = targets.filter(({ clicks }) => Number(clicks) > 20);
    const perClick = paid.map((row) => Number(row.total_cost) / Number(row.clicks));
    expect(Math.max(...perClick) / Math.min(...perClick)).toBeGreaterThan(1.5);
    for (const { impressions, clicks, purchases, sales } of targets) {
      expect(Number(clicks)).toBeLessThanOrEqual(Number(impressions));
      expect(Number(sales) > 0).toBe(Number(purchases) > 0);
    }
  });
});
