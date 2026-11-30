import { describe, expect, it } from "vitest";
import { homeGreeting } from "@/pages/launcher/CustomerHome/greeting";
import { getGreeting } from "./greeting";

// 03:32 UTC on Nov 4 is 7:32 PM on Nov 3 in Los Angeles and 10:32 AM in Ho Chi Minh City.
const NOW = new Date(Date.UTC(2026, 10, 4, 3, 32));

describe("getGreeting", () => {
  it("reads the part of the day in the zone it is given, not the browser's", () => {
    expect(getGreeting(NOW, "America/Los_Angeles")).toBe("Good evening");
    expect(getGreeting(NOW, "Asia/Ho_Chi_Minh")).toBe("Good morning");
    expect(getGreeting(new Date(Date.UTC(2026, 10, 4, 14, 0)), "UTC")).toBe("Good afternoon");
  });

  it("is the greeting the home prints, so chat and home agree at the same moment", () => {
    for (const zone of ["America/Los_Angeles", "Asia/Ho_Chi_Minh", "UTC"]) {
      expect(homeGreeting(null, NOW, zone)).toBe(getGreeting(NOW, zone));
    }
  });
});
