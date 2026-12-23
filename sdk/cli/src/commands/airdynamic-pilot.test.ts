import { spawnSync } from "node:child_process";
import { readFileSync, rmSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const here = dirname(fileURLToPath(import.meta.url));
const repo = resolve(here, "../../../..");
const pilot = join(repo, "crates/airdynamic/api/pilot/store_sales");

describe("the store_sales pilot template", () => {
  it("store_sales_bundle_is_fresh", () => {
    // Beside the committed file, not in a temp dir: the inline sourcemap names its source
    // relative to the output's folder, so the same flags elsewhere give a different file.
    const fresh = join(pilot, "world.fresh.js");
    try {
      // esbuild lives in sdk/typescript; the flags are `bundleDecisionModule`'s.
      const built = spawnSync(
        "pnpm",
        [
          "--dir",
          join(repo, "sdk/typescript"),
          "exec",
          "esbuild",
          join(pilot, "store_sales.world.ts"),
          "--bundle",
          "--format=esm",
          "--platform=neutral",
          "--sourcemap=inline",
          "--sources-content=false",
          `--outfile=${fresh}`
        ],
        { encoding: "utf8" }
      );
      expect(built.status, built.stderr).toBe(0);
      const committed = readFileSync(join(pilot, "world.js"), "utf8");
      expect(
        readFileSync(fresh, "utf8") === committed,
        "world.js is stale: rebuild it as pilot/store_sales/README.md says"
      ).toBe(true);
    } finally {
      rmSync(fresh, { force: true });
    }
  });
});
