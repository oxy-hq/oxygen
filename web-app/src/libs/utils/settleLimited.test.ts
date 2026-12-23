import { describe, expect, it } from "vitest";
import { settleLimited } from "./settleLimited";

describe("settleLimited", () => {
  it("runs no more than the limit at once and keeps the order of the items", async () => {
    let running = 0;
    let most = 0;
    const results = await settleLimited([1, 2, 3, 4, 5, 6, 7], 3, async (n) => {
      running += 1;
      most = Math.max(most, running);
      await Promise.resolve();
      await Promise.resolve();
      running -= 1;
      return n * 10;
    });
    expect(most).toBe(3);
    expect(results.map((r) => (r.status === "fulfilled" ? r.value : null))).toEqual([
      10, 20, 30, 40, 50, 60, 70
    ]);
  });

  it("reports a failure in its place and still tries the rest", async () => {
    const results = await settleLimited([1, 2, 3], 1, async (n) => {
      if (n === 2) throw new Error("no");
      return n;
    });
    expect(results.map((r) => r.status)).toEqual(["fulfilled", "rejected", "fulfilled"]);
  });

  it("answers nothing for nothing", async () => {
    expect(await settleLimited([], 4, async () => 1)).toEqual([]);
  });
});
