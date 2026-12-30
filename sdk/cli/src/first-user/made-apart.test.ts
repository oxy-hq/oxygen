/** What the second look is told of rows that are made up. */

import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, it } from "vitest";
import { localApp } from "../local-app/app.js";
import { copyOfShop } from "../testing/corner-shop.js";
import { ownApp } from "../testing/own-app.js";
import { madeApart } from "./made-apart.js";
import { claimsOf, lookAgain } from "./second-look.js";
import { madeUpRun } from "./testing/made-up-run.js";
import { saidPoint, verdict, withClaude } from "./testing/with-claude.js";

/** A view that no page and no function asks for, with a column that one of them has too. */
const VISITS = `
name: visits
table: shop.visits
dimensions: [{ name: item_name, type: string, expr: item_name, description: What was looked at. }]`;

it("the second look gets the data model's words on what the app names, and the app's own tables", async () => {
  const shop = localApp(copyOfShop());
  writeFileSync(join(shop.workspace as string, "semantics/views/visits.view.yml"), VISITS);
  const heard = withClaude({ checker: { answer: { verdicts: [verdict("1.1")] } } });
  const claims = claimsOf([madeUpRun(1, [saidPoint()])]);
  const known = { faults: ["save-note answered 500: no"], gaps: ["its table notes is empty"] };
  await lookAgain(claims, { app: shop.name, job: "Order.", ...known, apart: madeApart(shop) });
  const [given] = heard().map(({ content }) => content.map(({ text }) => text).join("\n"));
  expect(given).toContain("- units_sold = units: Units sold.");
  expect(given).toContain("- safety_stock: Units the shop never wants to go below.");
  expect(given).toContain("- notes (id, text, priority, written_at)");
  expect(given?.match(/^- item_number$/gm)).toHaveLength(1);
  expect(given).not.toMatch(/net_sales|What was looked at/);
  expect(given).toContain("missing in these rows:\n- its table notes is empty");
  expect(given).toContain("not for want of a row:\n- save-note answered 500: no");
});

it("tells the columns of a table from its rules, and says nothing where there is nothing", () => {
  const sql = `
    CREATE TABLE IF NOT EXISTS shop.deliveries ( -- one row (a van; a day)
      "id" bigint PRIMARY KEY, state text NOT NULL CHECK (state IN ('open', 'late')),
      total numeric(14, 2), CONSTRAINT one UNIQUE (id, state)
    );
    CREATE INDEX by_state ON shop.deliveries (state, total);`;
  expect(madeApart(ownApp({ migrations: { "0001.sql": sql } }))).toMatch(
    /holds:\n- deliveries \(id, state, total\)$/
  );
  expect(madeApart(ownApp({}))).toBe("");
});
