/**
 * The made-up shop the local-app commands are tested on
 * (`fixtures/corner-shop`): where it is, and answers for its order plan.
 */

import { cpSync, mkdirSync, mkdtempSync, symlinkSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
// @ts-expect-error -- the page's own plain JavaScript, typed below
import * as rule from "../../fixtures/corner-shop/apps/order-plan/page/rule.js";
import { type AnswerSource, type Rows, rowsAnswer } from "../local-app/answers.js";

export const CORNER_SHOP = fileURLToPath(new URL("../../fixtures/corner-shop", import.meta.url));

/** A copy of the shop to build and change; the folder of its app. */
export function copyOfShop(): string {
  const dir = mkdtempSync(join(tmpdir(), "corner-shop-"));
  cpSync(CORNER_SHOP, dir, { recursive: true });
  return join(dir, "apps", "order-plan");
}

/** Gives the shop the SDK's own esbuild, so that its functions run. A customer's app brings one. */
export function withBundler(dir: string): string {
  const sdk = createRequire(new URL("../../../typescript/package.json", import.meta.url));
  const esbuild = join(dirname(sdk.resolve("esbuild/package.json")), "bin", "esbuild");
  mkdirSync(join(dir, "node_modules", ".bin"), { recursive: true });
  symlinkSync(esbuild, join(dir, "node_modules", ".bin", "esbuild"));
  return dir;
}

/** What the order plan knows about one item. */
export interface ShopItem {
  unitsSold: number;
  leadTimeDays: number;
  safetyStock: number;
  onHand: number;
  packSize: number;
  unitCost: number;
}

/** The rule the page works its numbers out with: what a command found is held against it. */
export const planFor: (item: ShopItem) => { perDay: number; quantity: number; cost: number } =
  rule.planFor;

/** Three items, one of them discontinued, and what the order plan asks about them. */
const SHOP: Record<string, Rows> = {
  "items.item_number": {
    columns: [
      "items__item_number",
      "items__item_name",
      "items__supplier_id",
      "items__is_discontinued",
      "items__unit_cost",
      "items__safety_stock",
      "items__pack_size"
    ],
    rows: [
      ["CS-1001", "Bamboo tray", "S-1", false, 4.5, 20, 12],
      ["CS-1002", "Steel bottle", "S-2", false, 9, 10, 6],
      ["CS-1003", "Paper lamp", "S-1", true, 7, 5, 10]
    ]
  },
  "suppliers.supplier_id": {
    columns: ["suppliers__supplier_id", "suppliers__supplier_name", "suppliers__lead_time_days"],
    rows: [
      ["S-1", "Blue Heron Trading", 20],
      ["S-2", "Harbor Metals", 45]
    ]
  },
  "item_sales.item_number": {
    columns: ["item_sales__item_number", "item_sales__units_sold"],
    rows: [
      ["CS-1001", 90],
      ["CS-1002", 60],
      ["CS-1003", 30]
    ]
  },
  "stock_on_hand.item_number": {
    columns: ["stock_on_hand__item_number", "stock_on_hand__units_on_hand"],
    rows: [
      ["CS-1001", 100],
      ["CS-1002", 40],
      ["CS-1003", 0]
    ]
  }
};

/** Answers the order plan's four questions, whatever its dates are. */
export const shopAnswers: AnswerSource = async ({ kind, body }) => {
  if (kind !== "semantic") return undefined;
  const first = (body as { dimensions?: string[] }).dimensions?.[0] ?? "";
  const rows = SHOP[first];
  return rows && rowsAnswer(rows);
};
