import { describe, expect, it } from "vitest";
import { formatAge, formatBytes, formatDuration, readAt, tenantName } from "./format";
import { tenant } from "./legacy/fixtures";

describe("formatDuration", () => {
  it("reads at the size of the thing", () => {
    expect(formatDuration(45)).toBe("45 ms");
    expect(formatDuration(8300)).toBe("8.3 s");
    expect(formatDuration(496_000)).toBe("8 min 16 s");
    expect(formatDuration(3 * 3_600_000 + 5 * 60_000)).toBe("3 h 5 min");
    expect(formatDuration(2 * 86_400_000 + 4 * 3_600_000)).toBe("2 d 4 h");
  });
});

describe("readAt", () => {
  it("is a UTC clock time", () => {
    expect(readAt("2026-12-04T07:01:39.123456Z")).toBe("07:01:39 UTC");
    expect(readAt("not a time")).toBe("not a time");
  });
});

describe("formatBytes", () => {
  it("uses binary units", () => {
    expect(formatBytes(900)).toBe("900 B");
    expect(formatBytes(1536)).toBe("1.5 KiB");
    expect(formatBytes(5 * 1024 ** 3)).toBe("5.0 GiB");
  });
});

describe("tenantName", () => {
  it("names the workspace, and falls back to the Airhouse id", () => {
    expect(tenantName(tenant())).toBe("Acme / default");
    expect(tenantName(tenant({ org_name: null }))).toBe("default");
    expect(tenantName(tenant({ workspace_name: null, org_name: null }))).toBe("oxy-ws-acme");
  });
});

describe("formatAge", () => {
  it("names the age in the largest whole unit", () => {
    expect(formatAge(20)).toBe("1 min");
    expect(formatAge(490)).toBe("8 min");
    expect(formatAge(3 * 3600 + 120)).toBe("3 h");
    expect(formatAge(2 * 86_400 + 5)).toBe("2 d");
  });
});
