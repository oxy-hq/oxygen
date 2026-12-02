import { describe, expect, it } from "vitest";
import type { WorkspaceHealthEntry } from "@/services/api/workspaceHealth";
import {
  healthFreshness,
  needsAttention,
  notCheckedSince,
  STALE_AFTER_INTERVALS
} from "./workspaceHealthTone";

const NOW = Date.parse("2026-12-02T14:00:00Z");
const hoursAgo = (h: number) => new Date(NOW - h * 3_600_000).toISOString();
const entry = (checked_at: string | null, over: object = {}) => ({
  checked_at,
  schedule_enabled: true as boolean | null | undefined,
  interval_secs: 3600 as number | null | undefined,
  ...over
});

describe("healthFreshness", () => {
  it("is current within three of the workspace's own intervals", () => {
    expect(healthFreshness(entry(hoursAgo(STALE_AFTER_INTERVALS - 0.5)), NOW).stale).toBe(false);
    expect(healthFreshness(entry(hoursAgo(STALE_AFTER_INTERVALS + 0.5)), NOW).stale).toBe(true);
  });

  it("assumes the hourly default when the cadence is unknown", () => {
    expect(healthFreshness(entry(hoursAgo(4), { interval_secs: null }), NOW).stale).toBe(true);
  });

  it("says why a verdict stopped moving", () => {
    const why = (schedule_enabled: boolean | null | undefined) => {
      const f = healthFreshness(entry(hoursAgo(2400), { schedule_enabled }), NOW);
      return f.stale ? f.why : null;
    };
    expect(why(false)).toBe("opted_out");
    expect(why(null)).toBe("unscheduled");
    expect(why(true)).toBe("not_running");
    // A server too old to report the schedule: not "unscheduled", which it may not be.
    expect(why(undefined)).toBe("not_running");
  });

  it("calls a workspace never checked stale", () => {
    const f = healthFreshness(entry(null), NOW);
    expect(f.stale).toBe(true);
    expect(notCheckedSince(f, NOW)).toBe("never checked");
  });

  it("asks for attention for a stale verdict the platform owes, never for an opt-out", () => {
    const ws = (status: string, over: object) =>
      ({ status, ...entry(hoursAgo(2400)), ...over }) as unknown as WorkspaceHealthEntry;
    expect(needsAttention(ws("healthy", { schedule_enabled: true }), NOW)).toBe(true);
    expect(needsAttention(ws("healthy", { schedule_enabled: null }), NOW)).toBe(true);
    // Checks off in config.yml: absent, however bad the frozen verdict.
    expect(needsAttention(ws("unhealthy", { schedule_enabled: false }), NOW)).toBe(false);
    // A current verdict is judged on what it says.
    const fresh = (status: string) =>
      ({ status, ...entry(hoursAgo(1)) }) as unknown as WorkspaceHealthEntry;
    expect(needsAttention(fresh("degraded"), NOW)).toBe(true);
    expect(needsAttention(fresh("healthy"), NOW)).toBe(false);
  });

  it("names the last check by date", () => {
    const f = healthFreshness(entry("2026-08-31T10:24:36Z"), NOW);
    expect(notCheckedSince(f, NOW)).toBe("not checked since Aug 31");
  });
});
