import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Context } from "../context/resolve.js";
import { CliError, ExitCode } from "../util/errors.js";

const client = vi.hoisted(() => ({ call: vi.fn(), send: vi.fn() }));
vi.mock("./experiments-client.js", async (orig) => ({
  ...(await orig<typeof import("./experiments-client.js")>()),
  call: client.call,
  send: client.send
}));

import { runAirdynamicReport } from "./airdynamic-report.js";

const here = dirname(fileURLToPath(import.meta.url));
const BARS = resolve(here, "../../../../crates/airdynamic/api/pilot/store_sales/bars.json");

let root: string;
const ctx = (cwd: string): Context =>
  ({ cwd, placeholders: () => ({ workspace: "ws-1" }) }) as unknown as Context;

beforeEach(() => {
  root = mkdtempSync(join(tmpdir(), "oxyc-airdynamic-report-"));
  client.call.mockReset();
});
afterEach(() => rmSync(root, { recursive: true, force: true }));

interface Cell {
  n: number;
  vwe: number | null;
  coverage: number | null;
}

/** What the two read routes answer for `anomaly_monitor`'s net sales at the three bar horizons. */
function serve(cells: Record<number, Cell>): void {
  client.call.mockImplementation(async (_c: Context, _m: string, url: string) => {
    const rows = Object.entries(cells).map(([h, c]) => ({ h: Number(h), c }));
    const key = {
      target: "net_sales",
      producer: "anomaly_monitor",
      model_version: "v1"
    };
    if (url.includes("/scores")) {
      return rows.map(({ h, c }) => ({
        ...key,
        horizon: h,
        n: c.n,
        vwe: c.vwe,
        bias: 0.01,
        mean_log_score: null,
        n_zero_mass: 0,
        n_informative: c.n,
        pit_mean: 0.5,
        pit_var: 0.083
      }));
    }
    return rows.map(({ h, c }) => ({
      ...key,
      horizon: h,
      level: 0.95,
      n: c.n,
      covered: Math.round(c.n * (c.coverage ?? 0)),
      indet: 0,
      coverage: c.coverage,
      coverage_lo: (c.coverage ?? 0) - 0.02,
      coverage_hi: Math.min(1, (c.coverage ?? 0) + 0.02)
    }));
  });
}

const GOOD: Record<number, Cell> = {
  0: { n: 500, vwe: 0.11, coverage: 0.93 },
  6: { n: 500, vwe: 0.1, coverage: 0.96 },
  13: { n: 500, vwe: 0.11, coverage: 0.98 }
};

async function report(opts: { bars?: string; backfill?: boolean; json?: boolean }) {
  const out = vi.spyOn(process.stdout, "write").mockImplementation(() => true);
  try {
    const error = await runAirdynamicReport(ctx(root), "store_sales", opts).then(
      () => undefined,
      (e) => e
    );
    return { error, printed: out.mock.calls.map((c) => String(c[0])).join("") };
  } finally {
    out.mockRestore();
  }
}

describe("report", () => {
  it("report_passes_inside_the_bars", async () => {
    serve(GOOD);
    const { error, printed } = await report({ bars: BARS });
    expect(error).toBeUndefined();
    expect(printed.match(/PASS/g)?.length).toBeGreaterThanOrEqual(9);
    expect(printed).not.toContain("FAIL");
    const [, method, url] = client.call.mock.calls[0] ?? [];
    expect(method).toBe("GET");
    expect(url).toContain("/api/ws-1/airdynamic/worlds/store_sales/");
    expect(url).toContain("backfill=true");
    expect(url).toContain("producer=anomaly_monitor");
  });

  it("report_fails_a_low_n", async () => {
    serve({ ...GOOD, 6: { n: 399, vwe: 0.1, coverage: 0.96 } });
    const { error, printed } = await report({ bars: BARS });
    expect(error).toBeInstanceOf(CliError);
    expect((error as CliError).code).toBe(ExitCode.FAILURE);
    expect(printed).toMatch(/FAIL.*n 399 < 400/);
  });

  it("report_fails_outside_coverage", async () => {
    serve({ ...GOOD, 13: { n: 500, vwe: 0.11, coverage: 0.94 } });
    const { error, printed } = await report({ bars: BARS });
    expect((error as CliError).code).toBe(ExitCode.FAILURE);
    expect(printed).toMatch(/FAIL.*coverage 0\.940 outside \[0\.954, 1\.000\]/);
  });

  it("fails vwe outside its bound and a horizon with no row", async () => {
    serve({ 0: { n: 500, vwe: 0.14, coverage: 0.93 }, 6: GOOD[6] as Cell });
    const { error, printed } = await report({ bars: BARS });
    expect((error as CliError).code).toBe(ExitCode.FAILURE);
    expect(printed).toMatch(/FAIL.*vwe 0\.140 outside \[0\.092, 0\.132\]/);
    expect(printed).toMatch(/FAIL.*h=14.*no scores/);
  });

  it("prints n, vwe, bias and coverage without bars, and never fails", async () => {
    serve(GOOD);
    const { error, printed } = await report({ backfill: true });
    expect(error).toBeUndefined();
    expect(printed).toContain("anomaly_monitor");
    expect(printed).toMatch(/0\.110/);
    expect(printed).toMatch(/0\.95: 0\.930 \[0\.910, 0\.950\]/);
    expect(printed).not.toMatch(/PASS|FAIL/);
    expect(String(client.call.mock.calls[0]?.[2])).toContain("backfill=true");
  });

  it("emits the rows and verdicts as JSON", async () => {
    serve(GOOD);
    const { printed } = await report({ bars: BARS, json: true });
    const doc = JSON.parse(printed);
    expect(doc.passed).toBe(true);
    expect(doc.scores).toHaveLength(3);
    expect(doc.verdicts.length).toBeGreaterThan(0);
  });

  it("refuses a malformed bars file before any request", async () => {
    const path = join(root, "bars.json");
    writeFileSync(path, JSON.stringify({ producer: "p" }));
    const { error } = await report({ bars: path });
    expect((error as CliError).code).toBe(ExitCode.USAGE);
    expect(client.call).not.toHaveBeenCalled();
  });
});

describe("readBars", () => {
  it("refuses a null horizon entry and a missing spike_h", async () => {
    for (const horizons of [[null], [{ horizon: 0, vwe: [0, 1], coverage: [0, 1] }]]) {
      const path = join(root, "bars.json");
      writeFileSync(
        path,
        JSON.stringify({ producer: "p", target: "t", level: 0.95, min_n: 1, horizons })
      );
      const { error } = await report({ bars: path });
      expect((error as CliError).code).toBe(ExitCode.USAGE);
    }
  });
});

describe("bars.json", () => {
  it("is the frozen content of Call 67", () => {
    expect(JSON.parse(readFileSync(BARS, "utf8"))).toEqual({
      producer: "anomaly_monitor",
      target: "net_sales",
      backfill: true,
      level: 0.95,
      horizons: [
        { horizon: 0, spike_h: 1, vwe: [0.092, 0.132], coverage: [0.903, 0.963] },
        { horizon: 6, spike_h: 7, vwe: [0.088, 0.128], coverage: [0.933, 0.993] },
        { horizon: 13, spike_h: 14, vwe: [0.092, 0.132], coverage: [0.954, 1.0] }
      ],
      min_n: 400
    });
  });
});
