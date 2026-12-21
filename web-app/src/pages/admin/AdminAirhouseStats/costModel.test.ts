import { describe, expect, it } from "vitest";
import {
  costDetails,
  cpuTime,
  DASH,
  dataRead,
  hasCost,
  progress,
  showCostColumns
} from "./costModel";

describe("a figure that is absent is a dash, and a measured zero is a zero", () => {
  it("data read", () => {
    expect(dataRead(undefined)).toBe(DASH);
    expect(dataRead(null)).toBe(DASH);
    expect(dataRead(0)).toBe("0 B");
    expect(dataRead(702_988)).toBe("686.5 KiB");
    expect(dataRead(5_900_000)).toBe("5.6 MiB");
  });

  it("CPU time", () => {
    expect(cpuTime(undefined)).toBe(DASH);
    expect(cpuTime(0)).toBe("0 ms");
    expect(cpuTime(0.01)).toBe("10 ms");
    expect(cpuTime(8.3)).toBe("8.3 s");
    expect(cpuTime(125)).toBe("2 min 5 s");
  });

  it("a value that cannot be a figure is a dash, whatever the server let through", () => {
    for (const v of [-1, Number.NaN, Number.POSITIVE_INFINITY]) {
      expect(dataRead(v)).toBe(DASH);
      expect(cpuTime(v)).toBe(DASH);
    }
  });
});

describe("progress", () => {
  it("is a whole percent from 0 to 100", () => {
    expect(progress(0)).toBe("0%");
    expect(progress(42.5)).toBe("43%");
    expect(progress(42.4)).toBe("42%");
    expect(progress(100)).toBe("100%");
  });

  it("is nothing, never 0%, when it is absent or cannot be a percentage", () => {
    for (const v of [undefined, null, -0.1, 100.1, Number.NaN, Number.POSITIVE_INFINITY]) {
      expect(progress(v)).toBeNull();
    }
  });
});

describe("the figures that go under the statement", () => {
  it("lists each one the engine sent, in a fixed order, and no other", () => {
    expect(
      costDetails({
        peak_temp_bytes: 2048,
        rows_scanned: 99_999,
        read_requests: 3,
        peak_memory_bytes: 5_900_000
      })
    ).toEqual([
      { key: "read_requests", label: "Storage requests", value: "3" },
      { key: "rows_scanned", label: "Rows scanned", value: "99,999" },
      { key: "peak_memory", label: "Peak memory", value: "5.6 MiB" },
      { key: "spilled", label: "Spilled to disk", value: "2.0 KiB" }
    ]);
  });

  it("lists a measured zero (no spill) and omits an absent one", () => {
    expect(costDetails({ peak_temp_bytes: 0 })).toEqual([
      { key: "spilled", label: "Spilled to disk", value: "0 B" }
    ]);
    expect(costDetails({})).toEqual([]);
  });
});

describe("whether the cost columns are shown", () => {
  it("not for statements that carry no figure at all: the table is as it was", () => {
    expect(hasCost({})).toBe(false);
    expect(showCostColumns([{}, {}])).toBe(false);
    expect(showCostColumns([])).toBe(false);
  });

  it("when any statement has one, whichever it is", () => {
    for (const row of [
      { bytes_read: 0 },
      { cpu_seconds: 0 },
      { bytes_written: 5 },
      { rows_scanned: 1 },
      { from_cache: true }
    ]) {
      expect(hasCost(row), JSON.stringify(row)).toBe(true);
      expect(showCostColumns([{}, row])).toBe(true);
    }
  });

  it("a from_cache of false is not a figure", () => {
    expect(hasCost({ from_cache: false })).toBe(false);
  });
});
