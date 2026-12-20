import { describe, expect, it } from "vitest";
import type { WorkerDto } from "@/services/api/internalJobs";
import { agoLabel, loadPercent, mixedVersions, splitFleet, workerStatus } from "./workerFleetModel";

const NOW = Date.parse("2026-12-19T10:00:00Z");
const ago = (secs: number) => new Date(NOW - secs * 1000).toISOString();

const worker = (over: Partial<WorkerDto> & { worker_id: string }): WorkerDto => ({
  last_claim_at: null,
  inflight_count: 0,
  ...over
});

describe("agoLabel", () => {
  it("counts seconds under a minute and whole minutes after", () => {
    expect(agoLabel(ago(41), NOW)).toBe("41 s ago");
    expect(agoLabel(ago(185), NOW)).toBe("3 min ago");
    expect(agoLabel(ago(7_500), NOW)).toBe("2 h 5 min ago");
  });
  it("is null for an unknown or future time", () => {
    expect(agoLabel(null, NOW)).toBeNull();
    expect(agoLabel(ago(-30), NOW)).toBeNull();
  });
});

describe("workerStatus", () => {
  it("reads each registry state in its own word and tone", () => {
    expect(workerStatus(worker({ worker_id: "a", state: "live" }), "stale", NOW)).toEqual({
      label: "Live",
      tone: "ok",
      note: null
    });
    expect(
      workerStatus(worker({ worker_id: "a", state: "lost", last_seen_at: ago(420) }), "active", NOW)
    ).toEqual({ label: "Lost", tone: "danger", note: "stopped heartbeating 7 min ago" });
    expect(
      workerStatus(
        worker({ worker_id: "a", state: "stopped", stopped_at: ago(3_600) }),
        "stale",
        NOW
      )
    ).toEqual({ label: "Stopped", tone: "muted", note: "1 h ago" });
  });

  it("never lets the claim-age inference override the registry", () => {
    // Claimed a second ago, but the registry says it is lost.
    expect(workerStatus(worker({ worker_id: "a", state: "lost" }), "active", NOW).label).toBe(
      "Lost"
    );
  });

  it("uses the inference only for a worker with no registry row, and says so", () => {
    for (const state of ["unregistered", undefined] as const) {
      expect(workerStatus(worker({ worker_id: "a", state }), "idle", NOW)).toEqual({
        label: "No heartbeat data",
        tone: "muted",
        note: "by claims: idle"
      });
    }
  });
});

describe("loadPercent", () => {
  it("is inflight over capacity, clamped, and null when capacity is unknown", () => {
    expect(loadPercent({ inflight_count: 3, max_inflight: 12 })).toBe(25);
    expect(loadPercent({ inflight_count: 20, max_inflight: 12 })).toBe(100);
    expect(loadPercent({ inflight_count: 3, max_inflight: null })).toBeNull();
    expect(loadPercent({ inflight_count: 3 })).toBeNull();
    expect(loadPercent({ inflight_count: 0, max_inflight: 12 })).toBe(0);
  });
});

describe("mixedVersions", () => {
  const live = (id: string, version: string | null, state: WorkerDto["state"] = "live") =>
    worker({ worker_id: id, state, version });

  it("lists the versions live workers disagree on", () => {
    expect(mixedVersions([live("a", "1.2.0"), live("b", "1.3.0"), live("c", "1.3.0")])).toEqual([
      "1.2.0",
      "1.3.0"
    ]);
  });

  it("is empty when live workers agree, whatever the stopped and lost ones ran", () => {
    expect(
      mixedVersions([
        live("a", "1.3.0"),
        live("b", "1.3.0"),
        live("c", "1.1.0", "stopped"),
        live("d", "1.0.0", "lost")
      ])
    ).toEqual([]);
  });

  it("ignores workers that report no version", () => {
    expect(mixedVersions([live("a", "1.3.0"), live("b", null)])).toEqual([]);
  });
});

describe("splitFleet", () => {
  it("puts lost first, then live, then unregistered, and the stopped apart", () => {
    const { active, stopped } = splitFleet([
      worker({ worker_id: "s", state: "stopped", last_seen_at: ago(10) }),
      worker({ worker_id: "u", state: "unregistered", last_claim_at: ago(5) }),
      worker({ worker_id: "l1", state: "live", last_seen_at: ago(30) }),
      worker({ worker_id: "x", state: "lost", last_seen_at: ago(900) }),
      worker({ worker_id: "l2", state: "live", last_seen_at: ago(5) })
    ]);
    expect(active.map((w) => w.worker_id)).toEqual(["x", "l2", "l1", "u"]);
    expect(stopped.map((w) => w.worker_id)).toEqual(["s"]);
  });
});
