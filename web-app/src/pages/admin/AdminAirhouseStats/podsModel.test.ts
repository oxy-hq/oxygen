import { describe, expect, it } from "vitest";
import { podBody, pods } from "./monitorFixtures";
import {
  isOlderPod,
  meterFigure,
  meterShare,
  meterWarns,
  podFigures,
  podMeters,
  sharedQueryMax
} from "./podsModel";

describe("podMeters", () => {
  it("lists the four limits with what is used of each", () => {
    const meters = podMeters(podBody());
    expect(meters.map((m) => [m.id, meterFigure(m)])).toEqual([
      ["connections", "14 / 200"],
      ["queries", "3 / 48"],
      ["threads", "4 / 16"],
      ["warm", "3 / 8"]
    ]);
  });

  it("shows a meter with no limit as the figure alone, with no bar", () => {
    const body = podBody();
    const [connections] = podMeters({ ...body, connections: { ...body.connections, max: null } });
    expect(meterShare(connections)).toBeNull();
    expect(meterFigure(connections)).toBe("14");
    expect(meterWarns(connections)).toBe(false);
  });

  it("warns from 90 percent and not before", () => {
    const at = (value: number) => ({ id: "x", label: "x", value, max: 100 });
    expect(meterWarns(at(89))).toBe(false);
    expect(meterWarns(at(90))).toBe(true);
    expect(meterShare(at(150))).toBe(1);
  });
});

describe("podFigures", () => {
  it("draws an unmeasured cache hit ratio as a dash", () => {
    const body = podBody();
    const figures = podFigures({ ...body, cache: { ...body.cache, hit_ratio: null } });
    expect(figures.find((f) => f.id === "cache")?.value).toBe("—");
    expect(podFigures(body).find((f) => f.id === "cache")?.value).toBe("64%");
    expect(podFigures(body).find((f) => f.id === "failed")?.value).toBe("2 of 981");
  });
});

describe("podFigures unknown", () => {
  it("draws writes waited over 60 s as a dash when the pod did not say, and a zero as 0", () => {
    const body = podBody();
    const waited = (n: number | null) =>
      podFigures({ ...body, write_lock: { ...body.write_lock, waits_over_60s: n } }).find(
        (f) => f.id === "waited"
      )?.value;
    expect(waited(null)).toBe("—");
    expect(waited(0)).toBe("0");
  });
});

describe("sharedQueryMax", () => {
  it("is one maximum over every pod, rounded", () => {
    // The busiest minute in the fixture series has 20 queries.
    expect(sharedQueryMax(pods().pools)).toBe(20);
    expect(sharedQueryMax([])).toBe(2);
  });
});

describe("isOlderPod", () => {
  it("tells an older build from a pod that did not answer", () => {
    expect(isOlderPod("older Airhouse, no monitoring API")).toBe(true);
    expect(isOlderPod("no answer from Airhouse")).toBe(false);
  });
});
