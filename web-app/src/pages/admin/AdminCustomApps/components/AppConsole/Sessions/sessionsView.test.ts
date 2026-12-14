import { describe, expect, it } from "vitest";
import { readSessionsView, writeSessionsView } from "./sessionsView";

const read = (query: string) => readSessionsView(new URLSearchParams(query));
const write = (query: string, patch: Parameters<typeof writeSessionsView>[1]) =>
  writeSessionsView(new URLSearchParams(query), patch).toString();

describe("readSessionsView", () => {
  it("opens on Recordings, and on the tab the address names", () => {
    expect(read("")).toEqual({ tab: "recordings", recording: null });
    expect(read("tab=heatmaps")).toEqual({ tab: "heatmaps", recording: null });
    expect(read("tab=nope")).toEqual({ tab: "recordings", recording: null });
  });

  it("lands on a named recording in Recordings, whatever the tab says", () => {
    expect(read("tab=insights&recording=r-1")).toEqual({ tab: "recordings", recording: "r-1" });
  });
});

describe("writeSessionsView", () => {
  it("keeps the environment and drops the recording when the tab changes", () => {
    expect(write("env=staging&recording=r-1", { tab: "live" })).toBe("env=staging&tab=live");
    expect(write("env=staging&tab=live", { tab: "recordings" })).toBe("env=staging");
  });

  it("selects and clears a recording", () => {
    expect(write("tab=heatmaps", { recording: "r-2" })).toBe("recording=r-2");
    expect(write("recording=r-2", { recording: null })).toBe("");
  });
});
