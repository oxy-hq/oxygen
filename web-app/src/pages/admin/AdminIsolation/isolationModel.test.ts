import { describe, expect, it } from "vitest";
import type { IsolationSummary } from "@/services/api/adminIsolation";
import { exitLabel, formatMs, runStatus, SLOW_ACQUIRE_MS, summaryKpis } from "./isolationModel";

const summary = (over: Partial<IsolationSummary> = {}): IsolationSummary => ({
  days: 7,
  runs: 4,
  done: 3,
  failed: 0,
  in_flight: 1,
  acquire_p50_ms: 97.4,
  acquire_p95_ms: 140,
  model_calls: 6,
  failed_model_calls: 0,
  input_tokens: 12,
  output_tokens: 3_147,
  ...over
});

const kpi = (s: IsolationSummary, id: string) => {
  const found = summaryKpis(s).find((k) => k.id === id);
  if (!found) throw new Error(`no kpi ${id}`);
  return found;
};

describe("formatMs", () => {
  it("prints milliseconds, seconds and minutes", () => {
    expect(formatMs(97.4)).toBe("97 ms");
    expect(formatMs(2_412)).toBe("2.4 s");
    expect(formatMs(65_000)).toBe("1 min 5 s");
  });

  // No report is "not measured", which the strip draws as a dash: never "0 ms".
  it("keeps a missing figure missing", () => {
    expect(formatMs(null)).toBeNull();
    expect(formatMs(Number.NaN)).toBeNull();
  });
});

describe("runStatus", () => {
  it("colours only what needs a person", () => {
    expect(runStatus("done").tone).toBe("ok");
    expect(runStatus("failed").tone).toBe("danger");
    expect(runStatus("dead").label).toBe("Failed");
    expect(runStatus("running").tone).toBe("info");
    expect(runStatus("cancelled").tone).toBe("muted");
  });
});

describe("exitLabel", () => {
  it("names how the program ended, or nothing without a report", () => {
    expect(exitLabel({ exit_kind: "exited", exit_code: 0 })).toBe("exit 0");
    expect(exitLabel({ exit_kind: "killed", exit_code: null })).toBe("killed");
    expect(exitLabel({ exit_kind: "timed_out", exit_code: null })).toBe("timed out");
    expect(exitLabel({ exit_kind: null, exit_code: null })).toBeNull();
  });
});

describe("summaryKpis", () => {
  it("is calm when nothing failed and the pool answered warm", () => {
    const kpis = summaryKpis(summary());
    expect(kpis.map((k) => k.id)).toEqual([
      "runs",
      "failed",
      "acquire-p50",
      "acquire-p95",
      "model-calls"
    ]);
    expect(kpis.filter((k) => k.tone)).toEqual([]);
    expect(kpi(summary(), "runs").caption).toBe("1 running · last 7 days");
  });

  it("flags failed runs, a cold-start p95 and provider refusals", () => {
    const s = summary({ failed: 1, acquire_p95_ms: SLOW_ACQUIRE_MS, failed_model_calls: 2 });
    expect(kpi(s, "failed").tone).toBe("danger");
    expect(kpi(s, "failed").caption).toBe("25% of runs");
    expect(kpi(s, "acquire-p95").tone).toBe("warn");
    expect(kpi(s, "acquire-p95").caption).toBe("cold starts: pool ran dry");
    expect(kpi(s, "model-calls").tone).toBe("warn");
    expect(kpi(s, "model-calls").caption).toBe("2 refused by the provider");
  });

  it("draws an empty window as quiet zeros and unmeasured acquires", () => {
    const s = summary({
      runs: 0,
      done: 0,
      in_flight: 0,
      acquire_p50_ms: null,
      acquire_p95_ms: null,
      model_calls: 0,
      output_tokens: 0
    });
    expect(kpi(s, "runs").quiet).toBe(true);
    expect(kpi(s, "acquire-p50").value).toBeNull();
    expect(kpi(s, "acquire-p95").tone).toBeUndefined();
    expect(kpi(s, "failed").caption).toBe("last 7 days");
  });
});
