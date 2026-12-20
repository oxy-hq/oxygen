import { describe, expect, it } from "vitest";
import type { WorkerDto } from "@/services/api/internalJobs";
import { fleetLiveness, RETIRED_AFTER_SECS, workerGeneration } from "./workerLiveness";

const NOW = Date.parse("2026-12-02T14:40:00Z");
const ago = (secs: number) => new Date(NOW - secs * 1000).toISOString();
const pod = (rs: string, suffix: string) => `local·oxy-worker-${rs}-${suffix}·8ee7b1e3`;
const w = (worker_id: string, last: number | null, inflight_count = 0): WorkerDto => ({
  worker_id,
  last_claim_at: last === null ? null : ago(last),
  inflight_count
});

describe("workerGeneration", () => {
  it("reads the ReplicaSet out of a pod's worker id", () => {
    expect(workerGeneration(pod("6c87bd6bd7", "nxhhg"))).toBe("oxy-worker-6c87bd6bd7");
    expect(workerGeneration(pod("9d8c5fd7b", "ldwc5"))).toBe("oxy-worker-9d8c5fd7b");
  });
  it("has none for a worker that is not a Deployment pod", () => {
    expect(workerGeneration("local·my-laptop·8ee7b1e3")).toBeNull();
    expect(workerGeneration("w1")).toBeNull();
  });
});

describe("fleetLiveness", () => {
  it("retires an earlier rollout's silent pods while the current one claims", () => {
    // Prod, 2026-12-02: three ReplicaSets left behind, nine "stale" pods, nothing wrong.
    const live = fleetLiveness(
      [w(pod("6c87bd6bd7", "nxhhg"), 20), w(pod("69759f9bdb", "mhsjb"), 10_800)],
      NOW
    );
    expect(live.get(pod("6c87bd6bd7", "nxhhg"))).toBe("active");
    expect(live.get(pod("69759f9bdb", "mhsjb"))).toBe("retired");
  });

  it("never retires a worker that still holds work", () => {
    const live = fleetLiveness(
      [w(pod("6c87bd6bd7", "nxhhg"), 20), w(pod("69759f9bdb", "mhsjb"), 10_800, 2)],
      NOW
    );
    expect(live.get(pod("69759f9bdb", "mhsjb"))).toBe("stale");
  });

  it("retires nothing when no worker is claiming: a stopped fleet reads as stopped", () => {
    const live = fleetLiveness(
      [w(pod("6c87bd6bd7", "nxhhg"), 900), w(pod("69759f9bdb", "mhsjb"), 10_800)],
      NOW
    );
    expect([...live.values()]).toEqual(["stale", "stale"]);
  });

  it("keeps a current-rollout pod stale until its silence is long", () => {
    const fleet = (silent: number) =>
      fleetLiveness(
        [w(pod("6c87bd6bd7", "nxhhg"), 20), w(pod("6c87bd6bd7", "5jzxj"), silent)],
        NOW
      ).get(pod("6c87bd6bd7", "5jzxj"));
    expect(fleet(3600)).toBe("stale");
    expect(fleet(RETIRED_AFTER_SECS)).toBe("retired");
  });

  it("compares generations only within a Deployment", () => {
    // Serve pods claim queue rows too. The worker Deployment stalls while a serve pod
    // keeps claiming: its pods are down, not retired, however new the serve rollout is.
    const serve = "local·oxy-7f9c8d6b5a-q2w3e·11111111";
    const live = fleetLiveness(
      [
        w(serve, 20),
        w(pod("6c87bd6bd7", "nxhhg"), 1_800),
        w(pod("6c87bd6bd7", "5jzxj"), 7 * 3600),
        w(pod("69759f9bdb", "mhsjb"), 10_800)
      ],
      NOW
    );
    expect(live.get(serve)).toBe("active");
    expect(live.get(pod("6c87bd6bd7", "nxhhg"))).toBe("stale");
    expect(live.get(pod("6c87bd6bd7", "5jzxj"))).toBe("stale");
    // No live generation of its own Deployment supersedes it either.
    expect(live.get(pod("69759f9bdb", "mhsjb"))).toBe("stale");
  });

  it("still retires a Deployment's older rollout while its own new one claims", () => {
    const serve = "local·oxy-7f9c8d6b5a-q2w3e·11111111";
    const live = fleetLiveness(
      [w(serve, 20), w(pod("6c87bd6bd7", "nxhhg"), 30), w(pod("69759f9bdb", "mhsjb"), 10_800)],
      NOW
    );
    expect(live.get(pod("69759f9bdb", "mhsjb"))).toBe("retired");
  });

  it("leaves active and idle workers alone", () => {
    const live = fleetLiveness([w("a", 10), w("b", 120)], NOW);
    expect([...live.values()]).toEqual(["active", "idle"]);
  });
});

describe("fleetLiveness with the worker registry", () => {
  const reg = (
    id: string,
    state: WorkerDto["state"],
    last: number | null,
    inflight = 0
  ): WorkerDto => ({ ...w(id, last, inflight), state });

  it("calls a heartbeating worker alive however long it has gone without claiming", () => {
    // Silent for a day, but the registry hears it: idle, not stale.
    const live = fleetLiveness([reg("a", "live", 86_400), reg("b", "live", 10)], NOW);
    expect(live.get("a")).toBe("idle");
    expect(live.get("b")).toBe("active");
  });

  it("calls a worker that stopped heartbeating stale, even one that claimed a second ago", () => {
    expect(fleetLiveness([reg("a", "lost", 1)], NOW).get("a")).toBe("stale");
  });

  it("retires a worker that shut down cleanly, even one still holding work on paper", () => {
    expect(fleetLiveness([reg("a", "stopped", 30, 2)], NOW).get("a")).toBe("retired");
  });

  it("falls back to the claim-age rule only for unregistered workers", () => {
    const live = fleetLiveness(
      [
        reg("old", "unregistered", 10_800),
        reg(pod("6c87bd6bd7", "nxhhg"), "unregistered", 20),
        reg(pod("69759f9bdb", "mhsjb"), "unregistered", 10_800)
      ],
      NOW
    );
    expect(live.get("old")).toBe("stale");
    expect(live.get(pod("69759f9bdb", "mhsjb"))).toBe("retired");
  });
});
