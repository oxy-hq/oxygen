/**
 * What `capabilities.ts` and `function-engines.ts` derive from the generated
 * host contract, pinned so a regenerated file cannot reorder or drop it
 * unnoticed.
 */

import { describe, expect, it } from "vitest";

import { GATED_CAPABILITIES } from "./capabilities.js";
import { UPSERT_DIALECTS } from "./function-engines.js";
import { GATE_OPS } from "./host-contract.gen.js";

describe("the capability map and the generated host contract", () => {
  it("lists every gate once, in the host struct's order", () => {
    expect(GATED_CAPABILITIES.map((c) => c.hostField)).toEqual([
      "secrets_write",
      "email_send",
      "notify_kinds",
      "org_read",
      "platform_facts",
      "decisions",
      "storage_read",
      "storage_write",
      "oltp",
      "airhouse",
      "events",
      "calls",
      "customer_warehouse_writes",
      "frontline_devices",
      "source_uploads",
      "llm"
    ]);
    expect(GATED_CAPABILITIES.map((c) => c.hostField).sort()).toEqual(Object.keys(GATE_OPS).sort());
  });

  it("derives the upsert dialects from the host contract", () => {
    expect(UPSERT_DIALECTS).toEqual(["postgres", "duckdb"]);
  });
});
